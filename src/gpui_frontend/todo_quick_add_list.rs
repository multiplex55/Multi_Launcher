//! Checked management controls shared by standalone Todos and Dashboard Quick Add.
use super::*;
use crate::gpui_frontend::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::menu::ContextMenuExt;
use multi_launcher::actions::Action;
use multi_launcher::plugins::note::{self, NoteLinkMenuTarget};
use multi_launcher::plugins::todo::{
    CheckedTodoEditBasis, CheckedTodoListEdit, CheckedTodoOwner, CheckedTodoReceipt,
    CheckedTodoSnapshot, TodoEntry, quick_add_filtered_indices,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use multi_launcher::launcher::jump_mode::TargetKind;
#[path = "todo_jump.rs"]
pub(super) mod jump;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct RowKey {
    id: String,
    occurrence: usize,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowField {
    Priority,
    Tags,
}

struct PriorityScrub {
    motion: NumberDrag,
    last_preview: u8,
    original_text: String,
    original_accepted: u8,
    original_base: u8,
    original_conflict: bool,
    user_revision: u64,
}

struct RowFields {
    done_focus: FocusHandle,
    remove_focus: FocusHandle,
    base: TodoEntry,
    priority: Entity<InputState>,
    tags: Entity<InputState>,
    accepted_priority: u8,
    revision: u64,
    user_revision: u64,
    priority_conflict: bool,
    tags_conflict: bool,
    priority_drag: Rc<RefCell<Option<PriorityScrub>>>,
    _priority_subscription: Subscription,
    _tags_subscription: Subscription,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum ListOrigin {
    Dashboard(todo_quick_add::Origin),
    Standalone,
}

#[derive(Clone)]
pub(super) struct ListReceipt {
    pub(super) origin: ListOrigin,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host: WindowId,
}

impl From<todo_quick_add::Receipt> for ListReceipt {
    fn from(receipt: todo_quick_add::Receipt) -> Self {
        Self {
            origin: ListOrigin::Dashboard(receipt.origin),
            mount: receipt.mount,
            host: receipt.host,
        }
    }
}

impl ListReceipt {
    pub(super) fn dashboard(&self) -> Option<todo_quick_add::Receipt> {
        let ListOrigin::Dashboard(origin) = &self.origin else { return None };
        Some(todo_quick_add::Receipt {
            origin: origin.clone(),
            mount: self.mount.clone(),
            host: self.host,
        })
    }
}

#[derive(Clone)]
pub(super) struct Authority {
    pub(super) form: ListReceipt,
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
    LinkNote {
        request: Request,
        id: String,
        basis: CheckedTodoEditBasis,
        target: NoteLinkMenuTarget,
        notes_version: u64,
    },
    ClearCompleted {
        request: Request,
        reviewed: Vec<TodoEntry>,
    },
}

pub(super) type Handler = Rc<dyn Fn(Event, &mut Window, &mut Context<TodoQuickAddList>)>;

pub(super) fn management_handler(root: WeakEntity<RootWindow>) -> Handler {
    Rc::new(move |event, window, cx| {
        let root = root.clone();
        let list = cx.entity();
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                root.handle_todo_quick_add_list(list, event, window, cx);
            });
        });
    })
}

fn destructive_button_marker(button: Button, error: Hsla, enabled: bool) -> impl IntoElement {
    div()
        .relative()
        .flex_shrink_0()
        .child(button)
        .when(enabled, |button| {
            button.child(
                div()
                    .absolute()
                    .left(px(3.0))
                    .top(px(5.0))
                    .bottom(px(5.0))
                    .w(px(2.0))
                    .bg(error),
            )
        })
}

#[derive(Clone)]
struct ClearReview {
    authority: Authority,
    revision: u64,
    reviewed: Vec<TodoEntry>,
}

#[derive(Clone)]
enum PendingKind {
    Write,
    EditTags {
        key: RowKey,
        revision: u64,
        desired_tags: Vec<String>,
    },
    ClearCompleted(u64),
}

struct Pending {
    id: u64,
    kind: PendingKind,
}

pub(super) struct TodoQuickAddList {
    form: ListReceipt,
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
    adding: bool,
    feedback: Option<String>,
    handler: Handler,
}

impl TodoQuickAddList {
    pub(super) fn new(
        form: ListReceipt,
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
            adding: false,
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
        form: ListReceipt,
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

        let pending_kind = self.pending.as_ref().map(|pending| pending.kind.clone());
        let source_is_current = Arc::ptr_eq(&self.snapshot, &request.authority.snapshot);
        let mut completed = false;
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
                    completed = true;
                    if let Some(PendingKind::ClearCompleted(revision)) = pending_kind.as_ref()
                        && self
                            .clear_review
                            .as_ref()
                            .is_some_and(|review| review.revision == *revision)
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
        let owner_changed_from_preimage = !Arc::ptr_eq(&current, &request.authority.snapshot);
        if !Arc::ptr_eq(&self.snapshot, &current) {
            self.snapshot = current;
            self.clear_review = None;
        }
        self.sync_rows(window, cx);
        self.pending = None;

        if let Some(PendingKind::EditTags {
            key,
            revision,
            desired_tags,
        }) = pending_kind
        {
            let retry_input = self.rows.get_mut(&key).and_then(|fields| {
                if !completed && (!source_is_current || owner_changed_from_preimage) {
                    fields.tags_conflict = true;
                }
                let retry_latest = completed
                    && fields.revision > revision
                    && !fields.tags.read(cx).has_active_composition()
                    && !fields.tags_conflict
                    && !tags_match(&fields.tags.read(cx).value(), &fields.base.tags)
                    && fields.base.tags == desired_tags;
                retry_latest.then(|| fields.tags.clone())
            });
            if let Some(input) = retry_input {
                self.commit_row_edit(&key, RowField::Tags, &input, window, cx);
            }
        }
        cx.notify();
        true
    }

    fn busy(&self) -> bool {
        self.pending.is_some() || self.adding
    }

    pub(super) fn set_adding(&mut self, adding: bool, cx: &mut Context<Self>) {
        self.adding = adding;
        cx.notify();
    }

    pub(super) fn bound_to(&self, owner: &Arc<CheckedTodoOwner>) -> bool {
        Arc::ptr_eq(owner, &self.owner)
    }

    pub(super) fn blocks_close(&self, cx: &App) -> bool {
        self.busy() || self.rows.values().any(|fields| {
            fields.priority_drag.borrow().is_some()
                || fields.priority.read(cx).has_active_composition()
                || fields.tags.read(cx).has_active_composition()
                || fields.priority.read(cx).value().trim().parse::<u8>().ok() != Some(fields.base.priority)
                || !tags_match(&fields.tags.read(cx).value(), &fields.base.tags)
        })
    }

    pub(super) fn cancel_review(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.busy() && self.clear_review.take().is_some() {
            cx.notify();
            return true;
        }
        false
    }

    pub(super) fn focus_filter(&self, window: &mut Window, cx: &mut App) {
        self.filter.focus_handle(cx).focus(window, cx);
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

    pub(super) fn request_current(&self, request: &Request, window: &Window) -> bool {
        self.pending
            .as_ref()
            .is_some_and(|pending| pending.id == request.id)
            && self.receipt().matches(&request.authority)
            && self.snapshot_current(window)
    }

    pub(super) fn toggle_event_current(
        &self,
        request: &Request,
        id: &str,
        desired_done: bool,
        window: &Window,
    ) -> bool {
        if !self.request_current(request, window) {
            return false;
        }
        let mut entries = request
            .authority
            .snapshot
            .entries
            .iter()
            .filter(|entry| entry.id == id)
            .take(2);
        entries
            .next()
            .is_some_and(|entry| entry.done != desired_done && entries.next().is_none())
    }

    pub(super) fn edit_event_current(
        &self,
        request: &Request,
        id: &str,
        desired: &CheckedTodoListEdit,
        revision: u64,
        window: &Window,
        cx: &App,
    ) -> bool {
        if !self.request_current(request, window)
            || request
                .authority
                .snapshot
                .entries
                .iter()
                .filter(|entry| entry.id == id)
                .take(2)
                .count()
                != 1
        {
            return false;
        }
        let Some(fields) = self.rows.get(&RowKey {
            id: id.to_owned(),
            occurrence: 0,
        }) else {
            return false;
        };
        if fields.revision != revision {
            return false;
        }
        match desired {
            CheckedTodoListEdit::Priority(priority) => fields
                .priority
                .read(cx)
                .value()
                .trim()
                .parse::<u16>()
                .is_ok_and(|value| value.min(u16::from(u8::MAX)) as u8 == *priority),
            CheckedTodoListEdit::Tags(tags) => fields.tags.read(cx).value().as_str() == tags,
        }
    }

    pub(super) fn finish_unstarted_edit(
        &mut self,
        request: &Request,
        id: &str,
        desired: &CheckedTodoListEdit,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
            return;
        }
        let pending_kind = self.pending.take().map(|pending| pending.kind);
        let source_is_current = Arc::ptr_eq(&self.snapshot, &request.authority.snapshot)
            && Arc::ptr_eq(&self.owner.snapshot(), &request.authority.snapshot);
        let field = match desired {
            CheckedTodoListEdit::Priority(_) => RowField::Priority,
            CheckedTodoListEdit::Tags(_) => RowField::Tags,
        };
        let key = RowKey {
            id: id.to_owned(),
            occurrence: 0,
        };
        let pending_matches = match (pending_kind, field) {
            (Some(PendingKind::Write), RowField::Priority) => true,
            (
                Some(PendingKind::EditTags {
                    key: pending_key,
                    revision: pending_revision,
                    ..
                }),
                RowField::Tags,
            ) => pending_key == key && pending_revision == revision,
            _ => false,
        };

        let mut retry = None;
        if !pending_matches {
            self.feedback =
                Some("Todo edit changed before it could be saved; review and retry.".into());
        } else if !source_is_current || window.has_active_dialog(cx) {
            self.snapshot = self.owner.snapshot();
            self.clear_review = None;
            self.sync_rows(window, cx);
            self.feedback =
                Some("Todo changed before the edit could be saved; review and retry.".into());
        } else if let Some(fields) = self.rows.get(&key) {
            let conflicted = match field {
                RowField::Priority => fields.priority_conflict,
                RowField::Tags => fields.tags_conflict,
            };
            let input = match field {
                RowField::Priority => fields.priority.clone(),
                RowField::Tags => fields.tags.clone(),
            };
            if fields.revision > revision && !conflicted {
                retry = Some(input);
                self.feedback = None;
            } else {
                self.feedback =
                    Some("Todo edit changed before it could be saved; review and retry.".into());
            }
        } else {
            self.feedback =
                Some("Todo row is no longer available; refresh the list and retry.".into());
        }

        if let Some(input) = retry {
            self.commit_row_edit(&key, field, &input, window, cx);
        }
        cx.notify();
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
        if !window.is_window_active()
            || !self.authority_current(authority, window, cx)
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

    fn begin_link_note(
        &mut self,
        authority: &Authority,
        index: usize,
        entry: &TodoEntry,
        target: NoteLinkMenuTarget,
        notes_version: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.authority_current(authority, window, cx)
            || self.busy()
            || !self.row_is_writable(index, entry)
        {
            return;
        }
        if note::note_version() != notes_version {
            self.feedback = Some("The selected note changed; open the row menu again.".into());
            cx.notify();
            return;
        }
        let Some(basis) = self.owner.edit_basis(&self.snapshot, &entry.id) else {
            self.feedback = Some("Todo changed; refresh the list before linking a note.".into());
            cx.notify();
            return;
        };
        if basis.entry() != entry {
            self.feedback = Some("Todo changed; refresh the list before linking a note.".into());
            cx.notify();
            return;
        }
        let id = entry.id.clone();
        let Some(request) = self.reserve(authority.clone(), PendingKind::Write) else {
            return;
        };
        self.dispatch(
            Event::LinkNote {
                request,
                id,
                basis,
                target,
                notes_version,
            },
            window,
            cx,
        );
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
        let writing_tags = self
            .pending
            .as_ref()
            .and_then(|pending| match &pending.kind {
                PendingKind::EditTags {
                    key, desired_tags, ..
                } => Some((key, desired_tags)),
                _ => None,
            });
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
                    let tags_match_new = tags_match(&tags_value, &entry.tags);
                    let is_own_tags_postimage =
                        writing_tags.is_some_and(|(writing_key, desired)| {
                            writing_key == &key && desired == &entry.tags
                        });
                    if is_own_tags_postimage {
                        // The checked inline write may become visible before its async
                        // receipt is delivered. Keep a newer local draft on that row
                        // without misclassifying our own postimage as a conflicting edit.
                        fields.tags_conflict = false;
                    } else if tags_value.as_str() == previous_tags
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
                        done_focus: cx.focus_handle().tab_stop(true),
                        remove_focus: cx.focus_handle().tab_stop(true),
                        base: entry.clone(),
                        priority,
                        tags,
                        accepted_priority: entry.priority,
                        revision: 1,
                        user_revision: 1,
                        priority_conflict: false,
                        tags_conflict: false,
                        priority_drag: Rc::new(RefCell::new(None)),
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
        let tags_write_is_current = field == RowField::Tags && self.tags_write_is_current(key);
        let latest = self.owner.snapshot();
        if !self.form.mount.is_current()
            || self.form.host != window.window_handle().window_id()
            || !latest.actionable
            || latest.status.is_some()
            || window.has_active_dialog(cx)
            || (!tags_write_is_current && (self.busy() || !Arc::ptr_eq(&self.snapshot, &latest)))
        {
            return false;
        }
        let Some(fields) = self.rows.get(key) else {
            return false;
        };
        let input = match field {
            RowField::Priority => &fields.priority,
            RowField::Tags => &fields.tags,
        };
        input == source
    }

    fn tags_write_is_current(&self, key: &RowKey) -> bool {
        self.pending.as_ref().is_some_and(|pending| {
            matches!(&pending.kind, PendingKind::EditTags { key: writing_key, .. } if writing_key == key)
        })
    }

    fn priority_control(
        &self,
        key: &RowKey,
        authority: &Authority,
        input: &Entity<InputState>,
        disabled: bool,
        accessible_name: String,
        cx: &Context<Self>,
    ) -> AnyElement {
        let field = Input::new(input)
            .aria_label(accessible_name)
            .small()
            .w(px(42.0))
            .flex_shrink_0()
            .disabled(disabled);
        if disabled {
            return field.into_any_element();
        }

        let input_id = input.entity_id();
        let drag = self
            .rows
            .get(key)
            .map(|fields| fields.priority_drag.clone());
        let Some(drag) = drag else {
            return field.into_any_element();
        };
        let press_owner = cx.weak_entity();
        let move_owner = press_owner.clone();
        let release_owner = press_owner.clone();
        let press_key = key.clone();
        let move_key = key.clone();
        let release_key = key.clone();
        let press_authority = authority.clone();
        let move_authority = authority.clone();
        let release_authority = authority.clone();
        let press_input = input.clone();
        let move_input = input.clone();
        let release_input = input.clone();
        let move_drag = drag.clone();
        let release_drag = drag;

        div()
            .id(SharedString::from(format!(
                "todo-quick-add-priority-scrub-{}-{}",
                key.id, key.occurrence
            )))
            .relative()
            .w(px(42.0))
            .h(px(28.0))
            .flex_shrink_0()
            .cursor_col_resize()
            .child(field)
            .child(number_drag_area(
                move |event, window, cx| {
                    let started = press_owner
                        .update(cx, |view, cx| {
                            view.start_priority_scrub(
                                &press_key,
                                &press_authority,
                                &press_input,
                                event.position,
                                window,
                                cx,
                            )
                        })
                        .unwrap_or(false);
                    if started {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                },
                move |event, inside, window, cx| {
                    if event.pressed_button != Some(MouseButton::Left) {
                        move_drag.borrow_mut().take();
                        return;
                    }
                    if let Some(view) = move_owner.upgrade() {
                        let _ = view.update(cx, |view, cx| {
                            view.move_priority_scrub(
                                &move_key,
                                &move_authority,
                                input_id,
                                &move_input,
                                &move_drag,
                                event,
                                inside,
                                window,
                                cx,
                            );
                        });
                    }
                },
                move |event, inside, window, cx| {
                    let _ = release_owner.update(cx, |view, cx| {
                        view.end_priority_scrub(
                            &release_key,
                            &release_authority,
                            input_id,
                            &release_input,
                            event,
                            inside,
                            &release_drag,
                            window,
                            cx,
                        );
                    });
                },
            ))
            .into_any_element()
    }

    fn start_priority_scrub(
        &mut self,
        key: &RowKey,
        authority: &Authority,
        input: &Entity<InputState>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !window.is_window_active()
            || !self.authority_current(authority, window, cx)
            || self.busy()
        {
            return false;
        }
        let Some(fields) = self.rows.get(key) else {
            return false;
        };
        if fields.priority != *input
            || input.focus_handle(cx).is_focused(window)
            || input.read(cx).has_active_composition()
            || fields.priority_drag.borrow().is_some()
        {
            return false;
        }
        let scrub = PriorityScrub {
            motion: NumberDrag::new(
                position,
                f64::from(fields.accepted_priority),
                1.0,
                Precision::Whole,
                0.0..=255.0,
            ),
            last_preview: fields.accepted_priority,
            original_text: input.read(cx).value().to_string(),
            original_accepted: fields.accepted_priority,
            original_base: fields.base.priority,
            original_conflict: fields.priority_conflict,
            user_revision: fields.user_revision,
        };
        *fields.priority_drag.borrow_mut() = Some(scrub);
        true
    }

    fn move_priority_scrub(
        &mut self,
        key: &RowKey,
        authority: &Authority,
        input_id: gpui::EntityId,
        input: &Entity<InputState>,
        drag: &Rc<RefCell<Option<PriorityScrub>>>,
        event: &MouseMoveEvent,
        inside: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !window.is_window_active()
            || !self.authority_current(authority, window, cx)
            || event.pressed_button != Some(MouseButton::Left)
        {
            self.cancel_priority_scrub(key, input_id, input, drag, window, cx);
            return;
        }
        let Some(fields) = self.rows.get(key) else {
            drag.borrow_mut().take();
            return;
        };
        if fields.priority.entity_id() != input_id || fields.priority != *input {
            self.cancel_priority_scrub(key, input_id, input, drag, window, cx);
            return;
        }
        let next = drag.borrow_mut().as_mut().and_then(|drag| {
            drag.motion.update(
                event.position,
                inside,
                event.modifiers.shift,
                window.scale_factor(),
            )
        });
        let Some(next) = next else {
            return;
        };
        if let Some(scrub) = drag.borrow_mut().as_mut() {
            scrub.last_preview = next as u8;
        }
        if let Some(fields) = self.rows.get_mut(key) {
            fields.accepted_priority = next as u8;
        }
        self.feedback = None;
        input.update(cx, |input, cx| {
            input.set_value(format!("{next:.0}"), window, cx)
        });
        cx.notify();
    }

    fn cancel_priority_scrub(
        &mut self,
        key: &RowKey,
        input_id: gpui::EntityId,
        input: &Entity<InputState>,
        drag: &Rc<RefCell<Option<PriorityScrub>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if drag.borrow().is_none() {
            return;
        }
        let latest = self.owner.snapshot();
        if !Arc::ptr_eq(&self.snapshot, &latest) {
            self.snapshot = latest;
            self.clear_review = None;
            self.sync_rows(window, cx);
        }
        let Some(scrub) = drag.borrow_mut().take() else {
            return;
        };
        let Some(fields) = self.rows.get_mut(key) else {
            return;
        };
        if fields.priority.entity_id() != input_id || fields.priority != *input {
            return;
        }

        let user_typed_after = fields.user_revision != scrub.user_revision;
        let external_priority_changed = fields.base.priority != scrub.original_base;
        let restore_value = if external_priority_changed && !user_typed_after {
            fields.accepted_priority = fields.base.priority;
            fields.priority_conflict = false;
            Some(fields.base.priority.to_string())
        } else if !external_priority_changed && !user_typed_after {
            fields.accepted_priority = scrub.original_accepted;
            fields.priority_conflict = scrub.original_conflict;
            Some(scrub.original_text)
        } else {
            if external_priority_changed {
                fields.accepted_priority = fields.base.priority;
                fields.priority_conflict = true;
            } else {
                fields.accepted_priority = scrub.original_accepted;
            }
            None
        };
        if let Some(value) = restore_value {
            input.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        cx.notify();
    }

    fn end_priority_scrub(
        &mut self,
        key: &RowKey,
        authority: &Authority,
        input_id: gpui::EntityId,
        input: &Entity<InputState>,
        event: &MouseUpEvent,
        inside: bool,
        drag: &Rc<RefCell<Option<PriorityScrub>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !window.is_window_active()
            || !self.authority_current(authority, window, cx)
            || self.rows.get(key).is_none_or(|fields| {
                fields.priority.entity_id() != input_id || fields.priority != *input
            })
        {
            self.cancel_priority_scrub(key, input_id, input, drag, window, cx);
            return;
        }
        let Some(scrub) = drag.borrow_mut().take() else {
            return;
        };
        if scrub.motion.is_click(event.position, inside) {
            input.focus_handle(cx).focus(window, cx);
            input.update(cx, |input, cx| input.select_all(window, cx));
        } else {
            if let Some(fields) = self.rows.get_mut(key) {
                fields.revision = fields.revision.wrapping_add(1).max(1);
                fields.user_revision = fields.user_revision.wrapping_add(1).max(1);
                fields.priority_conflict = false;
            }
            self.commit_row_edit(key, RowField::Priority, input, window, cx);
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn preserve_priority_input_after_scrub(
        &mut self,
        key: &RowKey,
        source: &Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let current_value = source.read(cx).value().to_string();
        let Some(fields) = self.rows.get(key) else {
            return false;
        };
        if fields.priority != *source
            || fields
                .priority_drag
                .borrow()
                .as_ref()
                .is_none_or(|scrub| current_value == scrub.last_preview.to_string())
        {
            return false;
        }
        let scrub = fields.priority_drag.borrow_mut().take();
        let Some(scrub) = scrub else {
            return false;
        };

        let latest = self.owner.snapshot();
        let snapshot_changed = !Arc::ptr_eq(&self.snapshot, &latest);
        if snapshot_changed {
            self.snapshot = latest;
            self.clear_review = None;
            self.sync_rows(window, cx);
        }
        let same_input = if let Some(fields) = self.rows.get_mut(key)
            && fields.priority == *source
        {
            fields.revision = fields.revision.wrapping_add(1).max(1);
            fields.user_revision = fields.user_revision.wrapping_add(1).max(1);
            fields.accepted_priority = if fields.base.priority != scrub.original_base {
                fields.base.priority
            } else {
                scrub.original_accepted
            };
            fields.priority_conflict = false;
            true
        } else {
            false
        };
        if snapshot_changed && same_input && source.read(cx).value().as_str() != current_value {
            source.update(cx, |input, cx| input.set_value(current_value, window, cx));
        }
        self.feedback = None;
        cx.notify();
        true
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
        if field == RowField::Priority
            && matches!(event, InputEvent::Change)
            && self.preserve_priority_input_after_scrub(key, source, window, cx)
        {
            return;
        }
        if !self.row_input_current(key, field, source, window, cx) {
            return;
        }
        match event {
            InputEvent::Change => {
                if field == RowField::Priority
                    && self
                        .rows
                        .get(key)
                        .is_some_and(|fields| fields.priority_drag.borrow().is_some())
                {
                    return;
                }
                if let Some(fields) = self.rows.get_mut(key) {
                    fields.revision = fields.revision.wrapping_add(1).max(1);
                    fields.user_revision = fields.user_revision.wrapping_add(1).max(1);
                    match field {
                        RowField::Priority => fields.priority_conflict = false,
                        RowField::Tags => fields.tags_conflict = false,
                    }
                }
                self.feedback = None;
                if field == RowField::Tags && !source.read(cx).has_active_composition() {
                    self.commit_row_edit(key, field, source, window, cx);
                }
                cx.notify();
            }
            InputEvent::Blur
            | InputEvent::PressEnter {
                secondary: false,
                shift: false,
            } => {
                if field == RowField::Priority
                    && self
                        .rows
                        .get(key)
                        .is_some_and(|fields| fields.priority_drag.borrow().is_some())
                {
                    let input_id = source.entity_id();
                    let drag = self
                        .rows
                        .get(key)
                        .map(|fields| fields.priority_drag.clone());
                    if let Some(drag) = drag {
                        self.cancel_priority_scrub(key, input_id, source, &drag, window, cx);
                    }
                } else {
                    self.commit_row_edit(key, field, source, window, cx);
                }
            }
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
        let desired_tags = tags_from_input(&tags);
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
            RowField::Tags => tags_match(&tags, &old_base.tags),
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
        let pending_kind = match field {
            RowField::Priority => PendingKind::Write,
            RowField::Tags => PendingKind::EditTags {
                key: key.clone(),
                revision,
                desired_tags,
            },
        };
        let Some(request) = self.reserve(authority, pending_kind) else {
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

// Existing tags need not round-trip through the comma-separated editor.
fn tags_match(value: &str, saved: &[String]) -> bool {
    value == saved.join(", ") || tags_from_input(value) == saved
}

fn tags_from_input(value: &str) -> Vec<String> {
    value
        .split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
impl Render for TodoQuickAddList {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.render_management(&jump::Paint { jump: None, draft: None, publisher: None }, window, cx)
    }
}

impl TodoQuickAddList {
    pub(super) fn render_management(&mut self, paint: &jump::Paint<'_>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let latest = self.owner.snapshot();
        if !Arc::ptr_eq(&self.snapshot, &latest) {
            self.snapshot = latest;
            self.clear_review = None;
            // The parent may have started this frame against the preceding checked snapshot.
            cx.notify();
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
        let colors = appearance::current(cx).palette;
        let error = appearance::to_hsla(colors.error);
        let list = cx.entity().downgrade();

        let clear_authority = authority.clone();
        let clear_enabled = !blocked && can_clear && review.is_none();
        let clear = Button::new("todo-quick-add-clear-completed")
                .when_some(paint.jump, |button, jump| button.track_focus(&jump.handles[2]))
            .label("Clear Completed")
            .small()
            .disabled(blocked || !can_clear || review.is_some())
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.authority_current(&clear_authority, window, cx) {
                    view.begin_clear_review(window, cx);
                }
            }));
        let clear = destructive_button_marker(clear, error, clear_enabled);

        let mut body = div()
            .id("todo-quick-add-management")
            .flex()
            .flex_col()
            .gap(px(2.0))
            .when_some(self.feedback.clone(), |body, feedback| {
                body.child(Label::new(feedback).text_color(theme.danger))
            })
            .child(div().flex().items_center().child(paint.control(clear, 2, "Clear Completed", clear_enabled, cx)));

        if let Some(review) = review.clone() {
            let confirm_list = list.clone();
            let confirm_review = review.clone();
            let confirm = Button::new("todo-quick-add-clear-confirm")
                .when_some(paint.jump, |button, jump| button.track_focus(&jump.handles[3]))
                .label("Confirm")
                .small()
                .disabled(blocked)
                .on_click(move |_, window, cx| {
                    let _ = confirm_list.update(cx, |view, cx| {
                        view.confirm_clear(&confirm_review, window, cx);
                    });
                });
            let confirm = destructive_button_marker(confirm, error, !blocked);
            let cancel_list = list.clone();
            let cancel_review = review.clone();
            let cancel = Button::new("todo-quick-add-clear-cancel")
                .when_some(paint.jump, |button, jump| button.track_focus(&jump.handles[4]))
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
                    .child(paint.control(confirm, 3, "Confirm", !blocked, cx))
                    .child(paint.control(cancel, 4, "Cancel", !blocked, cx)),
            );
        }

        body = body
            .child(div().w_full().h(px(1.0)).bg(theme.border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.0))
                    .child(
                        Label::new("Filter")
                            .text_size(px(13.0))
                            .whitespace_nowrap()
                            .flex_shrink_0()
                            .w(px(33.0)),
                    )
                    .child(
                        paint.input(Input::new(&self.filter)
                            .aria_label("Filter Todos")
                            .small()
                            .min_w(px(72.0))
                            .w(px(240.0))
                            .max_w(px(240.0))
                            .disabled(blocked), "Filter", &self.filter, cx),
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
            .items_start()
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
            let tags_can_coalesce = self.tags_write_is_current(&key)
                && !dialog_open
                && !review_active
                && self.form.mount.is_current()
                && self.form.host == window.window_handle().window_id()
                && self.snapshot.status.is_none()
                && self.snapshot.actionable;
            let priority_control = self.priority_control(
                &key,
                &authority,
                &fields.priority,
                row_blocked || !writable,
                format!("{} priority", entry.text),
                cx,
            );
            let done = Checkbox::new(SharedString::from(format!(
                "todo-quick-add-done-{}-{}",
                row_id, key.occurrence
            )))
            .track_focus(&fields.done_focus)
            .tab_stop(true)
            .min_h(px(26.))
            .accessibility_label(format!("Complete {}", entry.text))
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
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(
                        CheckboxIndicator::new()
                            .checked(entry.done)
                            .size(px(16.0))
                            .flex_shrink_0()
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(appearance::to_hsla(colors.control_border))
                            .when(entry.done, |indicator| {
                                indicator
                                    .bg(appearance::to_hsla(colors.accent))
                                    .text_color(appearance::to_hsla(colors.primary_text))
                            })
                            .text_xs()
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if entry.done { "✓" } else { "" }),
                    )
                    .child(
                        Label::new(entry.text.replace('\n', " "))
                            .text_size(px(13.0))
                            .whitespace_nowrap()
                            .flex_shrink_0(),
                    ),
            );

            let remove_authority = authority.clone();
            let remove_entry = entry.clone();
            let remove_enabled = !row_blocked && writable;
            let remove_button = Button::new(SharedString::from(format!(
                "todo-quick-add-remove-{}-{}",
                row_id, key.occurrence
            )))
            .track_focus(&fields.remove_focus)
            .label("Remove")
            .small()
            .disabled(!remove_enabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.begin_remove(&remove_authority, index, &remove_entry, window, cx);
            }));
            let remove_button = destructive_button_marker(remove_button, error, remove_enabled);
            let link_authority = authority.clone();
            let link_entry = entry.clone();
            let link_owner = cx.weak_entity();
            let remove = div()
                .id(SharedString::from(format!(
                    "todo-quick-add-remove-surface-{}-{}",
                    row_id, key.occurrence
                )))
                .child(remove_button)
                .context_menu(move |mut menu, _, _| {
                    menu = menu.label("Link note");
                    match note::note_link_menu_targets_snapshot_with_version() {
                        Ok((notes_version, targets)) if !targets.is_empty() => {
                            for target in targets.iter().take(8).cloned() {
                                let valid_slug = !target.slug.is_empty()
                                    && !target.slug.contains('#')
                                    && !target.slug.chars().any(char::is_whitespace)
                                    && target.slug.trim_matches([',', '.', ';', ')'])
                                        == target.slug;
                                let unique = valid_slug
                                    && targets
                                        .iter()
                                        .filter(|other| other.slug == target.slug)
                                        .count()
                                        == 1;
                                let menu_owner = link_owner.clone();
                                let menu_authority = link_authority.clone();
                                let menu_entry = link_entry.clone();
                                let menu_target = target.clone();
                                menu = menu.item(
                                    PopupMenuItem::new(format!(
                                        "@note:{} {}",
                                        target.slug, target.title
                                    ))
                                    .disabled(!unique)
                                    .on_click(
                                        move |_, window, app| {
                                            let _ = menu_owner.update(app, |view, cx| {
                                                view.begin_link_note(
                                                    &menu_authority,
                                                    index,
                                                    &menu_entry,
                                                    menu_target.clone(),
                                                    notes_version,
                                                    window,
                                                    cx,
                                                );
                                            });
                                        },
                                    ),
                                );
                            }
                        }
                        Ok((_, _)) => {
                            menu = menu.item(PopupMenuItem::new("No saved notes").disabled(true));
                        }
                        Err(_) => {
                            menu =
                                menu.item(PopupMenuItem::new("Notes unavailable").disabled(true));
                        }
                    }
                    menu
                });

            let name = |field: &str| format!("row/{index}/{}/{}/{field}", key.occurrence, key.id);
            rows = rows.child(
                div()
                    .id(SharedString::from(format!(
                        "todo-quick-add-row-{}-{}",
                        entry.id, key.occurrence
                    )))
                    .flex()
                    .items_center()
                    .gap(px(6.0))
                    .px(px(4.0))
                    .min_h(px(28.0))
                    .min_w(px(340.0))
                    .child(paint.wrap(done, name("done"), "Done", TargetKind::Checkbox,
                        &fields.done_focus, remove_enabled, false, cx))
                    .child(paint.wrap(priority_control, name("priority"), "Priority", TargetKind::TextEntry,
                        &fields.priority.focus_handle(cx), remove_enabled, false, cx))
                    .child(paint.wrap(
                        Input::new(&fields.tags)
                            .aria_label(format!("{} tags", entry.text))
                            .small()
                            .w(px(112.0))
                            .flex_shrink_0()
                            .disabled((row_blocked && !tags_can_coalesce) || !writable),
                        name("tags"), "Tags", TargetKind::TextEntry, &fields.tags.focus_handle(cx), remove_enabled, false, cx))
                    .child(paint.wrap(remove.flex_shrink_0(), name("remove"), "Remove", TargetKind::Button,
                        &fields.remove_focus, remove_enabled, false, cx)),
            );
        }

        body.child(
            div()
                .id("todo-quick-add-list-scroll")
                .flex()
                .flex_col()
                .items_start()
                .min_w(px(0.0))
                .max_h(px(match self.form.origin {
                    ListOrigin::Standalone => 240.0,
                    ListOrigin::Dashboard(_) => 88.0,
                }))
                .overflow_y_scroll()
                .overflow_x_scroll()
                .track_scroll(&self.scroll)
                .vertical_scrollbar(&self.scroll)
                .horizontal_scrollbar(&self.scroll)
                .child(rows),
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::platform::app_data::AppDataRoot;
    use multi_launcher::plugins::todo::TODO_FILE;

    pub(super) fn with_standalone_list(
        data: &str,
        run: impl FnOnce(&mut TodoQuickAddList, &mut Window, &mut Context<TodoQuickAddList>, &RefCell<Vec<Event>>),
    ) {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        std::fs::write(root.path().join(TODO_FILE), data).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let events = Rc::new(RefCell::new(Vec::new()));
        let inbox = events.clone();
        let (handle, list) = app.update(|cx| {
            appearance::apply_saved_theme(&Default::default(), multi_launcher::gui::theme::SystemAppearance::Dark, cx);
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                let receipt = ListReceipt {
                    origin: ListOrigin::Standalone,
                    mount: utility_mount::MountOwner::default().attach(),
                    host: window.window_handle().window_id(),
                };
                cx.new(|cx| TodoQuickAddList::new(receipt, owner.clone(), window, cx,
                    Rc::new(move |event, _, _| inbox.borrow_mut().push(event))))
            }).unwrap()
        });
        app.update(|cx| {
            update_kit_window_content(handle, &list, cx, |list, window, cx| {
                list.sync_rows(window, cx);
                run(list, window, cx, &events);
            }).unwrap();
        });
        owner.shutdown();
    }

    #[::core::prelude::v1::test]
    fn todo_quick_add_standalone_untouched_literal_tags_do_not_block_close_or_write_on_blur() {
        with_standalone_list(r#"[{"id":"a","text":"One","done":false,"tags":[" a,b ","  keep   spaces  "]}]"#, |list, window, cx, events| {
            let key = RowKey { id: "a".into(), occurrence: 0 };
            let tags = list.rows[&key].tags.clone();
            assert!(!list.blocks_close(cx));
            list.commit_row_edit(&key, RowField::Tags, &tags, window, cx);
            assert!(events.borrow().is_empty());
            assert!(!list.blocks_close(cx));
            assert_eq!(list.snapshot.entries[0].tags, [" a,b ", "  keep   spaces  "]);
        });
    }

    #[::core::prelude::v1::test]
    fn todo_quick_add_standalone_rejects_cross_form_and_retired_review_actions() {
        let data = r#"[{"id":"a","text":"Show","done":true},{"id":"b","text":"Hidden","done":true},{"id":"c","text":"Keep","done":false}]"#;
        with_standalone_list(data, |list, window, cx, events| {
            let first = list.receipt();
            assert!(first.form.dashboard().is_none());
            let mut dashboard = first.clone();
            dashboard.form.origin = ListOrigin::Dashboard(todo_quick_add::Origin {
                slot: dashboard::SlotIdentity::Id { id: "test".into(), widget: "todos".into(), occurrence: 0 },
                generation: 1, epoch: 2, revision: 3,
            });
            assert!(!first.matches(&dashboard));
            let other = cx.new(|cx| TodoQuickAddList::new(
                dashboard.form.clone(), list.owner.clone(), window, cx, Rc::new(|_, _, _| panic!("unexpected dispatch")),
            ));
            list.filter.update(cx, |input, cx| input.set_value("Show", window, cx));
            assert!(other.read(cx).filter.read(cx).value().is_empty());
            list.begin_clear_review(window, cx);
            let cancelled = list.clear_review.clone().unwrap();
            assert_eq!(cancelled.reviewed.len(), 2);
            assert!(list.cancel_review(cx));
            list.confirm_clear(&cancelled, window, cx);
            assert!(events.borrow().is_empty());
            list.begin_clear_review(window, cx);
            let review = list.clear_review.clone().unwrap();
            list.confirm_clear(&cancelled, window, cx);
            assert!(events.borrow().is_empty());
            list.confirm_clear(&review, window, cx);
            assert!(list.blocks_close(cx));
            let Event::ClearCompleted { request, reviewed } = events.borrow_mut().pop().unwrap() else { panic!("wrong event") };
            assert_eq!(reviewed, review.reviewed);
            assert!(list.request_current(&request, window));
            let after = list.owner.clear_completed_checked(&first.snapshot, &reviewed, || true).unwrap();
            assert!(list.finish_request(&request, Ok(after), window, cx));
            assert!(!list.blocks_close(cx));
            assert_eq!(list.snapshot.entries.len(), 1);
            assert_eq!(list.snapshot.entries[0].id, "c");
            assert!(!list.authority_current(&first, window, cx));
            assert!(list.clear_review.is_none());
        });
    }

    #[::core::prelude::v1::test]
    fn todo_quick_add_standalone_rejects_concurrent_refresh_duplicate_ids_and_failed_load() {
        with_standalone_list(r#"[{"id":"a","text":"One","done":false}]"#, |list, window, cx, events| {
            let before = list.receipt();
            let key = RowKey { id: "a".into(), occurrence: 0 };
            let priority = list.rows[&key].priority.clone();
            priority.update(cx, |input, cx| input.set_value("4", window, cx));
            assert!(list.blocks_close(cx));
            list.commit_row_edit(&key, RowField::Priority, &priority, window, cx);
            let Event::Edit { request, id, desired, revision, .. } = events.borrow_mut().pop().unwrap() else { panic!("missing edit") };
            assert!(list.edit_event_current(&request, &id, &desired, revision, window, cx));
            list.owner.append("Concurrent".into(), "", 0, || true).unwrap();
            assert!(!list.edit_event_current(&request, &id, &desired, revision, window, cx));
            assert!(!list.authority_current(&before, window, cx));
            assert_eq!(list.owner.snapshot().entries[0].priority, 0);
        });
        with_standalone_list(r#"[{"id":"a","text":"One","done":true},{"id":"a","text":"Two","done":true}]"#, |list, window, cx, events| {
            assert!(!list.clear_is_writable());
            assert!(!list.row_is_writable(0, &list.snapshot.entries[0]));
            list.begin_clear_review(window, cx);
            assert!(list.clear_review.is_none() && events.borrow().is_empty());
        });
        with_standalone_list("invalid", |list, window, cx, events| {
            assert!(list.is_read_only());
            list.begin_clear_review(window, cx);
            assert!(list.clear_review.is_none() && events.borrow().is_empty());
        });
    }
}
