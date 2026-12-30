//! Retained profile-backed Todo view.
use super::*;
use gpui_kit::component::IndexPath;
use gpui_kit::component::input::{NumberInputEvent, StepAction};
use gpui_kit::component::select::{Select, SelectEvent, SelectState};
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::todo::{
    CheckedTodoEdit, CheckedTodoEditBasis, CheckedTodoOwner, CheckedTodoReceipt,
    CheckedTodoSnapshot, TodoEntry, TodoSortMode, sorted_todo_indices,
};

pub(super) fn navigation_admitted(root: bool, native: bool, owner: bool, active: bool, modal_clear: bool, restart_clear: bool) -> bool {
    root && native && owner && active && modal_clear && restart_clear
}

#[path = "todo_view_floating.rs"]
mod floating;

pub(super) use floating::{FLOATING_KEY, render_current_frame};

#[path = "todo_view_edit.rs"]
mod edit;
use edit::{EntryRequest, FINISH_EDIT, PreparedTodoDraft, TodoDraft, entry_request};

#[path = "todo_view_note_origin.rs"]
mod note_origin;
use note_origin::{NoteTodoHandoff, NoteTodoReveal};

#[path = "todo_view_controls.rs"]
mod controls;
use controls::{TodoNotePicker, TodoPriorityDrag, TodoRowMenuReceipt};
pub(super) use controls::TodoNoteOpenReceipt;

#[path = "todo_view_note_links.rs"]
mod note_links;
use note_links::NoteCatalog;

pub(super) const WAIT: &str = "Wait for the current Todo operation to finish.";

struct TodoEntryHandoff {
    owner: Arc<CheckedTodoOwner>,
    snapshot: Arc<CheckedTodoSnapshot>,
    basis: CheckedTodoEditBasis,
    permit: EffectPermit,
    origin_current: std::rc::Rc<dyn Fn(&RootWindow, bool, &App) -> bool>,
    replacement_query: Option<String>,
    gesture: Option<Arc<super::gesture_query::GestureTodoOpenReceipt>>,
}

struct ProvisionalTodoOpen {
    owner: EntityId,
    previous: Option<Entity<TodoView>>,
    source: Arc<super::gesture_query::GestureTodoOpenReceipt>,
    focus: FocusHandle,
    host: AnyWindowHandle,
}

#[derive(Clone)]
pub(super) struct TodoSearchEntry {
    owner: Arc<CheckedTodoOwner>,
    snapshot: Arc<CheckedTodoSnapshot>,
    id: String,
    membership: Option<(Arc<AtomicU64>, u64)>,
}

impl std::fmt::Debug for TodoSearchEntry {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("TodoSearchEntry")
            .field("id", &self.id)
            .field("generation", &self.snapshot.generation)
            .finish()
    }
}

impl PartialEq for TodoSearchEntry {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.owner, &other.owner)
            && Arc::ptr_eq(&self.snapshot, &other.snapshot)
            && self.id == other.id
            && match (&self.membership, &other.membership) {
                (Some((a, x)), Some((b, y))) => Arc::ptr_eq(a, b) && x == y,
                (None, None) => true,
                _ => false,
            }
    }
}

impl Eq for TodoSearchEntry {}

impl TodoSearchEntry {
    pub(super) fn pinned_parts(&self) -> (Arc<CheckedTodoOwner>, Arc<CheckedTodoSnapshot>, String) {
        (self.owner.clone(), self.snapshot.clone(), self.id.clone())
    }

    pub(super) fn bind_membership(&mut self, epoch: &Arc<AtomicU64>, revision: u64) {
        self.membership = Some((epoch.clone(), revision));
    }

    pub(super) fn is_current(&self, root: &RootWindow) -> bool {
        self.membership.as_ref().is_none_or(|(epoch, revision)| Arc::ptr_eq(epoch, &root.todo_membership_epoch) && epoch.load(Ordering::Acquire) == *revision)
            && root.todo_edit_search_enabled()
            && Arc::ptr_eq(&self.snapshot, &self.owner.snapshot())
            && root.todo_owner.lock().ok().and_then(|slot| slot.clone())
                .is_some_and(|current| current.is_ok_and(|current| Arc::ptr_eq(&current, &self.owner)))
    }
}

pub(super) fn pinned_todo_snapshot(slot: &search_providers::TodoOwnerSlot)
    -> Option<(Arc<CheckedTodoOwner>, Arc<CheckedTodoSnapshot>)>
{
    let owner = slot.lock().ok()?.as_ref()?.as_ref().ok()?.clone();
    let snapshot = owner.snapshot();
    snapshot.actionable.then_some((owner, snapshot))
}

pub(super) fn project_pinned_todos(slot: &search_providers::TodoOwnerSlot, query: &str)
    -> Vec<(Action, TodoSearchEntry)>
{
    let effective = multi_launcher::common::query::split_action_filters(query).0;
    let Some(filter) = multi_launcher::plugins::todo::todo_edit_filter(&effective) else {
        return Vec::new();
    };
    let Some((owner, _)) = pinned_todo_snapshot(slot) else { return Vec::new(); };
    todo_search_rows(owner, filter)
}

pub(super) fn pinned_todo_navigation(query: &str) -> Vec<Action> {
    let effective = multi_launcher::common::query::split_action_filters(query).0;
    search_providers::TodoViewBare.search(&effective)
}

fn todo_search_rows(
    owner: Arc<CheckedTodoOwner>,
    filter: &str,
) -> Vec<(Action, TodoSearchEntry)> {
    let snapshot = owner.snapshot();
    todo_search_rows_for_snapshot(owner, snapshot, filter)
}

pub(super) fn todo_search_rows_for_snapshot(
    owner: Arc<CheckedTodoOwner>,
    snapshot: Arc<CheckedTodoSnapshot>,
    filter: &str,
) -> Vec<(Action, TodoSearchEntry)> {
    if !snapshot.actionable {
        return Vec::new();
    }
    let mut id_counts = HashMap::new();
    for entry in snapshot.entries.iter() {
        *id_counts.entry(entry.id.as_str()).or_insert(0usize) += 1;
    }
    multi_launcher::plugins::todo::todo_edit_rows(
        filter, &snapshot.entries, &fuzzy_matcher::skim::SkimMatcherV2::default(),
    )
    .into_iter()
    .filter_map(|(index, action)| {
        let id = &snapshot.entries[index].id;
        (!id.trim().is_empty() && id_counts.get(id.as_str()) == Some(&1)).then(|| {
            (action, TodoSearchEntry { owner: owner.clone(), snapshot: snapshot.clone(), id: id.clone(), membership: None })
        })
    })
    .collect()
}

fn gesture_todo_row_current(
    results: &LauncherSearchResults, query: &str, row: &LauncherSearchResult, generation: u64,
) -> Option<TodoSearchEntry> {
    if results.resolve_result(generation, 0, query).as_ref() != Some(row) || row.action.args.is_some() {
        return None;
    }
    let LauncherResultOrigin::TodoEdit(entry) = &row.origin else { return None; };
    if !entry.snapshot.actionable
        || entry.membership.as_ref().is_none_or(|(epoch, revision)| epoch.load(Ordering::Acquire) != *revision)
        || !Arc::ptr_eq(&entry.snapshot, &entry.owner.snapshot())
    { return None; }
    let effective = multi_launcher::common::query::split_action_filters(query).0;
    let filter = multi_launcher::plugins::todo::todo_edit_filter(&effective)?;
    todo_search_rows_for_snapshot(entry.owner.clone(), entry.snapshot.clone(), filter).into_iter()
        .any(|(action, projected)| action == row.action && projected.id == entry.id)
        .then(|| entry.clone())
}

fn provisional_todo_can_restore<T: PartialEq>(issued: T, current: Option<T>, popup: bool, retired: bool) -> bool {
    current == Some(issued) && !popup && retired
}

enum TodoWrite {
    Toggle(CheckedTodoReceipt),
    ClearCompleted {
        snapshot: Arc<CheckedTodoSnapshot>,
        reviewed: Vec<TodoEntry>,
        membership: Arc<dyn Fn() -> bool + Send + Sync>,
    },
    Edit {
        basis: CheckedTodoEditBasis,
        desired: CheckedTodoEdit,
        revision: u64,
    },
    LinkNote {
        snapshot: Arc<CheckedTodoSnapshot>,
        id: String,
        target: multi_launcher::plugins::note::NoteLinkMenuTarget,
        notes_version: u64,
    },
}

#[derive(Clone)]
struct TodoClearReview {
    owner: Arc<CheckedTodoOwner>,
    snapshot: Arc<CheckedTodoSnapshot>,
    reviewed: Vec<TodoEntry>,
    mount: utility_mount::MountReceipt,
    membership: Arc<dyn Fn() -> bool + Send + Sync>,
    token: Arc<()>,
}

impl TodoClearReview {
    fn new(owner: Arc<CheckedTodoOwner>, snapshot: Arc<CheckedTodoSnapshot>, mount: utility_mount::MountReceipt, membership: Arc<dyn Fn() -> bool + Send + Sync>) -> Option<Self> {
        if !membership() || !snapshot.actionable || !Arc::ptr_eq(&snapshot, &owner.snapshot()) {
            return None;
        }
        let reviewed: Vec<_> = snapshot.entries.iter().filter(|entry| entry.done).cloned().collect();
        (!reviewed.is_empty()).then_some(Self { owner, snapshot, reviewed, mount, membership, token: Arc::new(()) })
    }

    fn current(&self, owner: &Arc<CheckedTodoOwner>, mount: &utility_mount::MountReceipt) -> bool {
        (self.membership)() && self.mount.is_current() && self.mount.matches(mount)
            && Arc::ptr_eq(&self.owner, owner)
            && Arc::ptr_eq(&self.snapshot, &owner.snapshot())
    }
}

struct PreparedTodoEditors {
    destination: utility_mount::MountReceipt,
    filter: Entity<InputState>,
    receipt: InputTransferReceipt,
    draft: Option<PreparedTodoDraft>,
}

pub(super) struct FilterTransfer {
    ticket: u64,
    source: utility_mount::MountReceipt,
    source_window: WindowId,
    source_native: Option<NativeWindow>,
    visibility_revision: u64,
    prepared: Option<PreparedTodoEditors>,
}

fn filter_transfer_error(error: TextareaTransferError) -> String {
    match error {
        TextareaTransferError::CompositionActive => {
            "Finish the active Todo filter composition before changing windows."
        }
        TextareaTransferError::NonPlainTextContent => {
            "The Todo filter cannot transfer its editor state."
        }
        TextareaTransferError::TextMismatch | TextareaTransferError::StaleReceipt => {
            "The Todo filter changed before the host transfer finished."
        }
    }
    .to_owned()
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|set| set.contains("todo"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "todo")
        && search_providers::search_routed(
            [&search_providers::TodoViewBare as &dyn Plugin],
            query,
            enabled,
            caps,
        )
        .iter()
        .any(|(name, row)| name == "todo" && row == action)
}

pub(super) struct TodoView {
    pub open: bool,
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) host: AnyWindowHandle,
    pub(super) native: Option<NativeWindow>,
    visibility: RootVisibility,
    pub(super) admission: Arc<RestartAdmission>,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    owner: Arc<Mutex<Option<Result<Arc<CheckedTodoOwner>, String>>>>,
    mount_owner: utility_mount::MountOwner,
    pub(super) mount: utility_mount::MountReceipt,
    focus: FocusHandle,
    filter: Entity<InputState>,
    _filter_subscription: Subscription,
    sort: TodoSortMode,
    sort_input: Entity<SelectState<Vec<String>>>,
    _sort_subscription: Subscription,
    rows_scroll: ScrollHandle,
    pending_draft_reveal: Option<u64>,
    draft: Option<TodoDraft>,
    draft_epoch: u64,
    draft_priority_subscription: Option<Subscription>,
    resume_draft_focus: Option<usize>,
    note_handoff: Option<NoteTodoHandoff>,
    note_reveal_epoch: u64,
    note_reveal: Option<NoteTodoReveal>,
    note_picker: Option<TodoNotePicker>,
    linked_note_catalog: Option<(Arc<CheckedTodoSnapshot>, Arc<NoteCatalog>)>,
    priority_drag: Option<TodoPriorityDrag>,
    clear_review: Option<TodoClearReview>,
    pub(super) busy: bool,
    pub(super) feedback: Option<String>,
    pub(super) geometry_error: Option<String>,
    transfer_epoch: u64,
    transfer: Option<FilterTransfer>,
    provisional_gesture: Option<ProvisionalTodoOpen>,
    focus_guard: Option<Subscription>,
    activation_guard: Option<Subscription>,
}

impl TodoView {
    pub(super) fn blocks_membership_change(&self) -> bool {
        self.open || self.busy || self.rehosting || self.draft.is_some() || self.transfer.is_some()
            || self.note_handoff.is_some() || self.note_reveal.is_some() || self.note_picker.is_some()
            || self.priority_drag.is_some() || self.pending_draft_reveal.is_some()
    }

    fn new(
        root: WeakEntity<RootWindow>,
        owner: Arc<Mutex<Option<Result<Arc<CheckedTodoOwner>, String>>>>,
        native: Option<NativeWindow>,
        visibility: RootVisibility,
        admission: Arc<RestartAdmission>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mount_owner = utility_mount::MountOwner::default();
        let mount = mount_owner.attach();
        let filter = cx.new(|cx| InputState::new(window, cx));
        let subscription = Self::subscribe_filter(&filter, cx);
        let (sort_input, sort_subscription) =
            Self::make_sort(TodoSortMode::Priority, &mount, window, cx);
        Self {
            open: true,
            root,
            host: window.window_handle(),
            native,
            visibility,
            admission,
            popout: false,
            rehosting: false,
            owner,
            mount_owner,
            mount,
            focus: cx.focus_handle(),
            filter,
            _filter_subscription: subscription,
            sort: TodoSortMode::Priority,
            sort_input,
            _sort_subscription: sort_subscription,
            rows_scroll: ScrollHandle::new(),
            pending_draft_reveal: None,
            draft: None,
            draft_epoch: 0,
            draft_priority_subscription: None,
            resume_draft_focus: None,
            note_handoff: None,
            note_reveal_epoch: 0,
            note_reveal: None,
            note_picker: None,
            linked_note_catalog: None,
            priority_drag: None,
            clear_review: None,
            busy: false,
            feedback: None,
            geometry_error: None,
            transfer_epoch: 0,
            transfer: None,
            provisional_gesture: None,
            focus_guard: None,
            activation_guard: None,
        }
    }
    fn subscribe_filter(filter: &Entity<InputState>, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe(filter, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
    }

    fn make_sort(
        mode: TodoSortMode,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Entity<SelectState<Vec<String>>>, Subscription) {
        let index = match mode {
            TodoSortMode::Priority => 0,
            TodoSortMode::Name => 1,
        };
        let input = cx.new(|cx| {
            SelectState::new(
                vec!["Priority".to_owned(), "Name".to_owned()],
                Some(IndexPath::new(index)),
                window,
                cx,
            )
        });
        let mount = mount.clone();
        let subscription = cx.subscribe_in(
            &input,
            window,
            move |view: &mut Self, source, event: &SelectEvent<Vec<String>>, window, cx| {
                if !mount.matches(&view.mount)
                    || &view.sort_input != source
                    || view.host_close_blocked()
                    || !view.mounted(window.window_handle().window_id(), view.popout)
                    || !window.is_window_active()
                    || window.has_active_dialog(cx)
                {
                    return;
                }
                let SelectEvent::Confirm(Some(value)) = event else {
                    return;
                };
                view.sort = match value.as_str() {
                    "Priority" => TodoSortMode::Priority,
                    "Name" => TodoSortMode::Name,
                    _ => return,
                };
                cx.notify();
            },
        );
        (input, subscription)
    }

    pub(super) fn mounted(&self, window: WindowId, popout: bool) -> bool {
        self.open
            && self.mount.is_current()
            && self.host.window_id() == window
            && self.popout == popout
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.mounted(window.window_handle().window_id(), self.popout)
            && self.focus.contains_focused(window, cx)
    }

    pub(super) fn focus_host(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mounted(window.window_handle().window_id(), self.popout) {
            if self.rehosting && self.transfer.is_some() {
                self.focus.focus(window, cx);
            } else if let (Some(draft), Some(field)) = (&self.draft, self.resume_draft_focus) {
                draft.focus(Some(field), window, cx);
            } else {
                self.filter.focus_handle(cx).focus(window, cx);
            }
        }
    }

    pub(super) fn replace_host(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.clear_review = None;
        self.mount = self.mount_owner.attach();
        self.host = host;
        self.native = native;
        self.focus = cx.focus_handle();
        (self.sort_input, self._sort_subscription) =
            Self::make_sort(self.sort, &self.mount, window, cx);
    }

    fn reopen(&mut self, native: NativeWindow, window: &mut Window, cx: &mut Context<Self>) {
        if self.host.window_id() != window.window_handle().window_id() {
            let value = self.filter.read(cx).value();
            let next = cx.new(|cx| InputState::new(window, cx).default_value(value));
            let transferred = self
                .filter
                .read(cx)
                .preflight_transfer_to(&next.read(cx))
                .and_then(|receipt| {
                    self.filter
                        .read(cx)
                        .validate_transfer_to(&next.read(cx), receipt)
                })
                .and_then(|receipt| {
                    self.filter.update(cx, |source, cx| {
                        next.update(cx, |target, cx| {
                            target.apply_prevalidated_transfer_from(source, receipt, cx)
                        })
                    })
                });
            self.feedback = transferred.err().map(|error| {
                format!(
                    "The Todo filter was restored, but its text history could not transfer. {}",
                    filter_transfer_error(error)
                )
            });
            self._filter_subscription = Self::subscribe_filter(&next, cx);
            self.filter = next;
        } else {
            self.feedback = None;
        }
        self.replace_host(window.window_handle(), Some(native), window, cx);
        self.popout = false;
        self.open = true;
    }

    pub(super) fn host_close_blocked(&self) -> bool {
        self.busy || self.rehosting || self.note_reveal.is_some()
    }

    pub(super) fn shutdown(&mut self) {
        self.provisional_gesture = None;
        self.mount_owner.retire();
        self.open = false;
        self.rehosting = false;
        self.transfer = None;
        self.draft = None;
        self.pending_draft_reveal = None;
        self.draft_priority_subscription = None;
        self.resume_draft_focus = None;
        self.note_handoff = None;
        self.note_reveal = None;
        self.note_picker = None;
        self.priority_drag = None;
        self.clear_review = None;
        self.focus_guard = None;
        self.activation_guard = None;
    }

    pub(super) fn gesture_open_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.provisional_gesture.as_ref().is_none_or(|open| {
            root.todo_view.as_ref().is_some_and(|view| view.entity_id() == open.owner)
                && open.source.root_current(root, cx)
        })
    }

    pub(super) fn settle_gesture_open(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.provisional_gesture.take() else { return; };
        if self.popout { return; }
        let candidate_focus = self.draft.as_ref().map(|draft| draft.text_input().focus_handle(cx))
            .unwrap_or_else(|| self.focus.clone());
        self.shutdown();
        let retired = self.mount.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let Some(root) = root.upgrade() else { return; };
            let ProvisionalTodoOpen { owner, previous, source, focus, host } = open;
            let restored = root.update(cx, |root, cx| {
                let current = root.todo_view.as_ref().is_some_and(|view| {
                    let view = view.read(cx);
                    !view.open && !retired.is_current() && view.mount.matches(&retired)
                });
                if !provisional_todo_can_restore(owner, root.todo_view.as_ref().map(|view| view.entity_id()), root.todo_popup.is_some(), current) {
                    return false;
                }
                if root.floating_workspace.is_mounted(FLOATING_KEY, floating::identity(&retired)) {
                    root.floating_workspace.unmount(FLOATING_KEY);
                }
                root.todo_view = previous;
                cx.notify();
                true
            });
            if restored {
                let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                    if source.root_current(root, cx) && window.is_window_active()
                        && !window.has_active_prompt() && !window.has_active_dialog(cx)
                        && root.native_window.is_some_and(|native| checked_native_window(window).ok().flatten() == Some(native)
                            && current_foreground_identity() == Some(native.identity))
                        && window.focused(cx).as_ref() == Some(&candidate_focus) {
                        focus.focus(window, cx);
                    }
                });
            }
        }).detach();
    }

    pub(super) fn transfer_source_current(
        &self,
        root: &RootWindow,
        window: &Window,
        cx: &App,
        modal: bool,
    ) -> bool {
        if let Some(current) = self.inherited_source_current(window, cx, modal) {
            return current
                && self.transfer.as_ref().is_some_and(|transfer| {
                    transfer.prepared.as_ref().is_some_and(|prepared| {
                        prepared.destination.is_current()
                            && prepared.destination.matches(&self.mount)
                            && self.popout
                    })
                });
        }
        if self.provisional_gesture.is_some()
            && (!self.gesture_open_current(root, cx)
                || window.has_active_prompt()
                || checked_native_window(window).ok().flatten() != root.native_window
                || root.root_menu_or_dialog_open(&window.context_stack()))
        {
            return false;
        }
        !modal
            && root.action_sheet.is_none()
            && self.open
            && self.rehosting
            && !self.busy
            && !self.admission.is_fenced()
            && self.transfer.as_ref().is_some_and(|transfer| {
                transfer.source_window == window.window_handle().window_id()
                    && root
                        .root_window
                        .is_some_and(|host| host.window_id() == transfer.source_window)
                    && transfer.prepared.as_ref().is_some_and(|prepared| {
                        prepared.destination.is_current()
                            && prepared.destination.matches(&self.mount)
                            && self.popout
                    })
                    && window.is_window_active()
                    && transfer.source_native.is_some_and(|native| {
                        root.native_window == Some(native)
                            && current_foreground_identity() == Some(native.identity)
                            && json_utility::native_host_current(
                                &self.visibility,
                                transfer.visibility_revision,
                                Some(native),
                                false,
                            )
                    })
            })
    }

    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.mounted(window.window_handle().window_id(), self.popout)
            && !self.rehosting
            && !self.admission.is_fenced()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && self.native.is_some_and(|native| {
                current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(
                        &self.visibility,
                        self.visibility.request_revision.load(Ordering::Acquire),
                        Some(native),
                        self.popout,
                    )
            })
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                root.action_sheet.is_none()
                    && (self.popout
                        || root.external_owner_is_current(window.focused(cx).as_ref(), window, cx))
            })
    }

    pub(super) fn handle_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        // The Sort select moves focus to Kit's List while its popup is open.
        if self.note_picker.is_some()
            || context_stack_has_primary(&window.context_stack(), "List")
            || !self.owns_focus(window, cx)
            || !self.current(window, cx)
        {
            return false;
        }
        if !held {
            if self.clear_review.is_some() && !self.busy {
                self.clear_review = None;
                self.feedback = None;
                cx.notify();
            } else {
                self.close(window, cx);
            }
        }
        true
    }

    pub(super) fn focus_filter_after_dock(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.popout && self.focus.is_focused(window) && self.current(window, cx) {
            self.focus_host(window, cx);
        }
    }

    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) || self.host_close_blocked() {
            return;
        }
        let native_host = self.popout;
        let focused = self.owns_focus(window, cx);
        self.shutdown();
        let _ = self.root.update(cx, |root, cx| {
            root.floating_workspace.unmount(FLOATING_KEY);
            panel_stack::retire(&mut root.panel_stack, Panel::TodoViewDialog);
            if native_host {
                root.drain_todo_geometry(cx, true);
            } else if focused && window.is_window_active() {
                root.query.focus_handle(cx).focus(window, cx);
            }
            cx.notify();
        });
        if native_host {
            window.remove_window();
        }
        cx.notify();
    }

    fn request_rehost(&mut self, target: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx)
            || !self.owns_focus(window, cx)
            || self.host_close_blocked()
            || self.popout == target
            || self.filter.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            })
            || self
                .draft
                .as_ref()
                .is_some_and(|draft| draft.composing(window, cx))
        {
            return;
        }
        let Some(native) = self.native else {
            return;
        };
        let gesture = hash_dock::Gesture {
            source: native,
            foreground_authorized: true,
            visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
        };
        self.resume_draft_focus = self
            .draft
            .as_ref()
            .and_then(|draft| draft.focused_field(window, cx));
        self.note_picker = None;
        self.priority_drag = None;
        self.feedback = None;
        self.rehosting = true;
        let source = self.mount.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_todo_rehost(target, Some(gesture), source, None, cx)
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn begin_transfer(
        &mut self,
        source: &utility_mount::MountReceipt,
    ) -> Result<Option<u64>, String> {
        if !self.mount.matches(source)
            || !source.is_current()
            || self.busy
            || self.transfer.is_some()
        {
            return Err(WAIT.into());
        }
        self.transfer_epoch = self.transfer_epoch.wrapping_add(1).max(1);
        let ticket = self.transfer_epoch;
        self.transfer = Some(FilterTransfer {
            ticket,
            source: source.clone(),
            source_window: self.host.window_id(),
            source_native: self.native,
            visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
            prepared: None,
        });
        Ok(Some(ticket))
    }

    pub(super) fn prepare_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.mount.matches(destination)
            || !self.mounted(window.window_handle().window_id(), self.popout)
        {
            return Err("The Todo View destination changed before filter transfer.".into());
        }
        let transfer = self
            .transfer
            .as_mut()
            .filter(|transfer| Some(transfer.ticket) == ticket && transfer.source.matches(source))
            .ok_or_else(|| "The Todo View host changed before filter transfer.".to_owned())?;
        let value = self.filter.read(cx).value();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(value));
        let preflight = self
            .filter
            .read(cx)
            .preflight_transfer_to(&input.read(cx))
            .map_err(filter_transfer_error)?;
        let draft = self
            .draft
            .as_ref()
            .map(|draft| draft.prepare_transfer(window, cx))
            .transpose()?;
        transfer.prepared = Some(PreparedTodoEditors {
            destination: destination.clone(),
            filter: input,
            receipt: preflight,
            draft,
        });
        Ok(())
    }

    pub(super) fn commit_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if let Some(open) = &self.provisional_gesture {
            let source_current = self.root.upgrade().is_some_and(|root| {
                open.host.update(cx, |_, source_window, app| {
                    let modal = source_window.has_active_dialog(app);
                    let root = root.read(app);
                    !source_window.has_active_prompt()
                        && !modal
                        && checked_native_window(source_window).ok().flatten() == root.native_window
                        && !root.root_menu_or_dialog_open(&source_window.context_stack())
                        && self.gesture_open_current(root, app)
                }).unwrap_or(false)
            });
            if !source_current || !window.is_window_active() || window.has_active_prompt()
                || window.has_active_dialog(cx)
                || self.native.is_none_or(|native| {
                    checked_native_window(window).ok().flatten() != Some(native)
                        || current_foreground_identity() != Some(native.identity)
                })
            {
                return Err("The Todo gesture source or destination changed before the host switch.".into());
            }
        }
        let PreparedTodoEditors {
            destination: issued,
            filter: next,
            receipt: preflight,
            mut draft,
        } = self
            .transfer
            .as_mut()
            .filter(|transfer| Some(transfer.ticket) == ticket && transfer.source.matches(source))
            .and_then(|transfer| transfer.prepared.take())
            .ok_or_else(|| "The Todo View filter transfer was superseded.".to_owned())?;
        if !issued.matches(destination)
            || !self.mount.matches(destination)
            || !self.mounted(window.window_handle().window_id(), self.popout)
        {
            return Err("The Todo View destination changed before filter transfer.".into());
        }
        let validated = self
            .filter
            .read(cx)
            .validate_transfer_to(&next.read(cx), preflight)
            .map_err(filter_transfer_error)?;
        let validated_draft = match (&mut self.draft, &mut draft) {
            (Some(current), Some(next)) => Some(current.validate_transfer(next, cx)?),
            (None, None) => None,
            _ => return Err("The Todo draft changed before the host switch.".into()),
        };
        let inherited = self.prepare_inherited_entry(window, cx)?;
        self.filter
            .update(cx, |old, cx| {
                next.update(cx, |new, cx| {
                    new.apply_prevalidated_transfer_from(old, validated, cx)
                })
            })
            .map_err(filter_transfer_error)?;
        self._filter_subscription = Self::subscribe_filter(&next, cx);
        self.filter = next;
        if let (Some(current), Some(next), Some(validated)) =
            (&mut self.draft, draft, validated_draft)
        {
            current.install_transfer(next, validated, cx)?;
        }
        self.install_inherited_entry(inherited, window, cx);
        self.subscribe_draft_priority(window, cx);
        self.transfer = None;
        Ok(())
    }

    pub(super) fn restore_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        restored: &utility_mount::MountReceipt,
        window: &mut Window,
    ) -> Result<(), String> {
        if !self.mount.matches(restored)
            || !restored.is_current()
            || !self.transfer.as_ref().is_some_and(|transfer| {
                Some(transfer.ticket) == ticket
                    && transfer.source.matches(source)
                    && transfer.source_window == window.window_handle().window_id()
            })
        {
            return Err("The original Todo View filter host changed.".into());
        }
        self.transfer = None;
        Ok(())
    }

    pub(super) fn cancel_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
    ) {
        if self.transfer.as_ref().is_some_and(|transfer| {
            Some(transfer.ticket) == ticket && transfer.source.matches(source)
        }) {
            self.transfer = None;
        }
    }

    fn subscribe_draft_priority(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.draft_priority_subscription = self.draft.as_ref().map(|draft| {
            let revision = draft.revision;
            cx.subscribe_in(
                draft.priority_input(),
                window,
                move |view: &mut Self, source, event: &NumberInputEvent, window, cx| {
                    let mount = view.mount.clone();
                    if !view.draft_action_current(revision, &mount, window, cx) {
                        return;
                    }
                    let Some(draft) = &view.draft else {
                        return;
                    };
                    if draft.priority_input() != source || draft.composing(window, cx) {
                        return;
                    }
                    let NumberInputEvent::Step(action) = event;
                    let step = match action {
                        StepAction::Increment => 1,
                        StepAction::Decrement => -1,
                    };
                    draft.step_priority(step, window, cx);
                },
            )
        });
    }

    fn draft_action_current(
        &self,
        revision: u64,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        !self.busy
            && mount.is_current()
            && mount.matches(&self.mount)
            && self.current(window, cx)
            && self.owns_focus(window, cx)
            && self
                .draft
                .as_ref()
                .is_some_and(|draft| draft.revision == revision)
    }

    fn reveal_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(draft) = &self.draft {
            self.pending_draft_reveal = Some(draft.revision);
            if self.provisional_gesture.is_none() {
                draft.focus(None, window, cx);
            }
            cx.notify();
        }
    }

    fn install_checked_draft(
        &mut self,
        basis: CheckedTodoEditBasis,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.note_picker = None;
        self.priority_drag = None;
        self.draft = Some(TodoDraft::new(basis, revision, window, cx));
        self.subscribe_draft_priority(window, cx);
        self.feedback = None;
        self.reveal_draft(window, cx);
        cx.notify();
    }

    fn entry_handoff_error(&self, id: &str, cx: &App) -> Option<&'static str> {
        if self.host_close_blocked() || self.note_picker.is_some() || self.note_handoff.is_some() {
            return Some(WAIT);
        }
        (entry_request(
            self.draft.as_ref().map(|draft| (draft.id(), draft.dirty(cx))),
            id,
        ) == EntryRequest::RefuseDirty).then_some(FINISH_EDIT)
    }

    fn install_handoff_entry(
        &mut self,
        owner: &Arc<CheckedTodoOwner>,
        snapshot: &Arc<CheckedTodoSnapshot>,
        basis: CheckedTodoEditBasis,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.mounted(window.window_handle().window_id(), self.popout)
            || window.has_active_dialog(cx)
            || self.admission.is_fenced()
            || !Arc::ptr_eq(snapshot, &owner.snapshot())
            || !self.owner.lock().ok().and_then(|slot| slot.clone())
                .is_some_and(|current| current.is_ok_and(|current| Arc::ptr_eq(&current, owner)))
        {
            return false;
        }
        if let Some(error) = self.entry_handoff_error(&basis.entry().id, cx) {
            self.feedback = Some(error.into());
            cx.notify();
            return false;
        }
        self.resume_draft_focus = Some(0);
        if self.draft.as_ref().is_some_and(|draft| draft.id() == basis.entry().id && draft.dirty(cx)) {
            self.feedback = None;
            self.reveal_draft(window, cx);
        } else {
            self.draft_epoch = self.draft_epoch.wrapping_add(1).max(1);
            self.install_checked_draft(basis, self.draft_epoch, window, cx);
        }
        true
    }

    fn gesture_destination_current(&self, source: &super::gesture_query::GestureTodoOpenReceipt,
        window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.current(window, cx) && !window.has_active_prompt() && !window.has_active_dialog(cx)
            && self.native.is_some_and(|native| checked_native_window(window).ok().flatten() == Some(native))
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                source.root_current(root, cx) && !root.root_menu_or_dialog_open(&window.context_stack())
                    && root.todo_view.as_ref().is_some_and(|view| view.entity_id() == cx.entity().entity_id())
            })
    }

    fn begin_edit(
        &mut self,
        id: &str,
        snapshot: Arc<CheckedTodoSnapshot>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.host_close_blocked() || !self.current(window, cx) || !self.owns_focus(window, cx) {
            return;
        }
        let Some(Ok(owner)) = self.owner.lock().ok().and_then(|slot| slot.clone()) else {
            return;
        };
        if !Arc::ptr_eq(&snapshot, &owner.snapshot()) {
            return;
        }
        self.draft_epoch = self.draft_epoch.wrapping_add(1).max(1);
        let revision = self.draft_epoch;
        match entry_request(
            self.draft
                .as_ref()
                .map(|draft| (draft.id(), draft.dirty(cx))),
            id,
        ) {
            EntryRequest::Reuse => {
                self.reveal_draft(window, cx);
                cx.notify();
                return;
            }
            EntryRequest::RefuseDirty => {
                self.feedback = Some(FINISH_EDIT.into());
                cx.notify();
                return;
            }
            EntryRequest::Open => {}
        }
        let host = self.host;
        let mount = self.mount.clone();
        let filter = self.filter.read(cx).value();
        let issued_focus = window.focused(cx);
        let id = id.to_owned();
        let worker_owner = owner.clone();
        let worker_snapshot = snapshot.clone();
        let task = cx
            .background_executor()
            .spawn(async move { worker_owner.edit_basis(&worker_snapshot, &id) });
        cx.spawn(async move |weak, cx| {
            let basis = task.await;
            let _ = host.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |view, cx| {
                    if view.draft_epoch != revision
                        || !mount.is_current()
                        || !mount.matches(&view.mount)
                        || view.host_close_blocked()
                        || !view.current(window, cx)
                        || window.focused(cx) != issued_focus
                        || !view.owns_focus(window, cx)
                        || view.filter.read(cx).value() != filter
                        || !Arc::ptr_eq(&snapshot, &owner.snapshot())
                        || !view
                            .owner
                            .lock()
                            .ok()
                            .and_then(|slot| slot.clone())
                            .is_some_and(|current| {
                                current.is_ok_and(|current| Arc::ptr_eq(&current, &owner))
                            })
                    {
                        return;
                    }
                    let Some(basis) = basis else {
                        view.feedback = Some(
                            "That todo is no longer available or has a duplicate identity.".into(),
                        );
                        cx.notify();
                        return;
                    };
                    if entry_request(
                        view.draft
                            .as_ref()
                            .map(|draft| (draft.id(), draft.dirty(cx))),
                        &basis.entry().id,
                    ) == EntryRequest::RefuseDirty
                    {
                        view.feedback = Some(FINISH_EDIT.into());
                        cx.notify();
                        return;
                    }
                    view.install_checked_draft(basis, revision, window, cx);
                });
            });
        })
        .detach();
    }

    fn clear_draft(&mut self) {
        self.draft_epoch = self.draft_epoch.wrapping_add(1).max(1);
        self.draft = None;
        self.pending_draft_reveal = None;
        self.draft_priority_subscription = None;
        self.resume_draft_focus = None;
        self.note_picker = None;
        self.priority_drag = None;
    }

    fn save_draft(
        &mut self,
        revision: u64,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.draft_action_current(revision, mount, window, cx) {
            return;
        }
        let Some(draft) = &self.draft else {
            return;
        };
        if draft.composing(window, cx) {
            return;
        }
        let desired = match draft.desired(cx) {
            Ok(desired) => desired,
            Err(message) => {
                self.feedback = Some(message.into());
                cx.notify();
                return;
            }
        };
        let basis = draft.basis().clone();
        let Some(Ok(owner)) = self.owner.lock().ok().and_then(|slot| slot.clone()) else {
            return;
        };
        self.start_checked_write(
            owner,
            TodoWrite::Edit {
                basis,
                desired,
                revision,
            },
            window,
            cx,
        );
    }

    fn cancel_draft(
        &mut self,
        revision: u64,
        mount: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.draft_action_current(revision, mount, window, cx) {
            self.clear_draft();
            self.feedback = None;
            self.filter.focus_handle(cx).focus(window, cx);
            cx.notify();
        }
    }

    fn toggle(
        &mut self,
        snapshot: Arc<multi_launcher::plugins::todo::CheckedTodoSnapshot>,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy || !self.current(window, cx) || window.has_active_dialog(cx) {
            return;
        }
        let Some(Ok(owner)) = self.owner.lock().ok().and_then(|slot| slot.clone()) else {
            return;
        };
        let Some(receipt) = owner.receipt(&snapshot, &action) else {
            self.feedback = Some("Todo selection changed; refresh the list.".into());
            cx.notify();
            return;
        };
        self.start_checked_write(owner, TodoWrite::Toggle(receipt), window, cx);
    }

    fn begin_clear_completed(
        &mut self, owner: Arc<CheckedTodoOwner>, snapshot: Arc<CheckedTodoSnapshot>,
        mount: &utility_mount::MountReceipt, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.host_close_blocked() || self.clear_review.is_some() || !self.current(window, cx)
            || !mount.is_current() || !mount.matches(&self.mount)
            || !self.owner.lock().ok().and_then(|slot| slot.clone()).is_some_and(|state| {
                state.is_ok_and(|current| Arc::ptr_eq(&current, &owner))
            })
        { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let membership = root.read(cx).todo_membership_guard();
        self.clear_review = TodoClearReview::new(owner, snapshot, mount.clone(), membership);
        self.feedback = self.clear_review.is_none().then(|| "Completed Todos cannot be safely cleared; refresh the list.".into());
        cx.notify();
    }

    fn finish_clear_completed(
        &mut self, review: &TodoClearReview, confirm: bool, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.busy || !self.current(window, cx) || !review.mount.is_current()
            || !review.mount.matches(&self.mount)
            || !self.clear_review.as_ref().is_some_and(|active| Arc::ptr_eq(&active.token, &review.token))
        { return; }
        self.clear_review = None;
        self.feedback = None;
        if confirm {
            let owner = self.owner.lock().ok().and_then(|slot| slot.clone()).and_then(Result::ok);
            let Some(owner) = owner.filter(|owner| review.current(owner, &self.mount)) else {
                self.feedback = Some("Completed Todos changed; review them again.".into());
                cx.notify();
                return;
            };
            self.start_checked_write(owner, TodoWrite::ClearCompleted {
                snapshot: review.snapshot.clone(), reviewed: review.reviewed.clone(), membership: review.membership.clone(),
            }, window, cx);
        }
        cx.notify();
    }

    fn start_checked_write(
        &mut self,
        owner: Arc<CheckedTodoOwner>,
        write: TodoWrite,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft_revision = match &write {
            TodoWrite::Edit { revision, .. } => Some(*revision),
            TodoWrite::Toggle(_) | TodoWrite::LinkNote { .. } | TodoWrite::ClearCompleted { .. } => None,
        };
        let cleared_count = match &write {
            TodoWrite::ClearCompleted { reviewed, .. } => Some(reviewed.len()),
            _ => None,
        };
        let Some(native) = self.native else {
            return;
        };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let admission = self.admission.clone();
        let visibility = self.visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let popout = self.popout;
        let draft_focus = self
            .draft
            .as_ref()
            .and_then(|draft| draft.focused_field(window, cx));
        self.focus.focus(window, cx);
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        self.focus_guard = Some(cx.on_focus_out(&self.focus, window, move |_, _, _, _| {
            blur.store(false, Ordering::Release);
        }));
        let active = lease.clone();
        self.activation_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                active.store(false, Ordering::Release);
            }
        }));
        self.busy = true;
        self.feedback = None;
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let task = cx.background_executor().spawn(async move {
            let current = || {
                lease.load(Ordering::Acquire)
                    && worker_mount.is_current()
                    && !admission.is_fenced()
                    && json_utility::native_host_current(
                        &visibility,
                        revision,
                        Some(native),
                        popout,
                    )
                    && current_foreground_identity() == Some(native.identity)
            };
            let outcome = match write {
                TodoWrite::Toggle(receipt) => owner.toggle(&receipt, current),
                TodoWrite::ClearCompleted { snapshot, reviewed, membership } => {
                    owner.clear_completed_checked(&snapshot, &reviewed, || current() && membership())
                }
                TodoWrite::Edit { basis, desired, .. } => owner.edit(&basis, &desired, current),
                TodoWrite::LinkNote { snapshot, id, target, notes_version } => {
                    let same_row = || current() && Arc::ptr_eq(&owner.snapshot(), &snapshot);
                    match owner.edit_basis(&snapshot, &id).filter(|_| same_row()) {
                        Some(basis) => owner.link_note(&basis, &target, notes_version, same_row),
                        None => Err(anyhow::anyhow!("Todo selection changed; refresh the list.")),
                    }
                }
            };
            (permit, outcome)
        });
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let (_permit, outcome) = task.await;
            let settled = weak
                .update(cx, |view, cx| {
                    if view.mounted(host.window_id(), popout) && mount.matches(&view.mount) {
                        view.busy = false;
                        view.focus_guard = None;
                        view.activation_guard = None;
                        match outcome {
                            Err(error) => view.feedback = Some(error.to_string()),
                            Ok(_)
                                if draft_revision.is_some()
                                    && view.draft.as_ref().is_some_and(|draft| {
                                        Some(draft.revision) == draft_revision
                                    }) =>
                            {
                                view.clear_draft();
                                view.feedback = None;
                            }
                            Ok(_) => {
                                if let Some(count) = cleared_count {
                                    view.feedback = Some(format!("Cleared {count} completed Todo(s)."));
                                }
                            }
                        }
                        cx.notify();
                        return true;
                    }
                    false
                })
                .unwrap_or(false);
            if settled && draft_revision.is_some() {
                let _ = host.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if mount.is_current()
                            && mount.matches(&view.mount)
                            && view.focus.is_focused(window)
                            && view.current(window, cx)
                        {
                            if let Some(draft) = &view.draft {
                                if Some(draft.revision) == draft_revision {
                                    draft.focus(draft_focus, window, cx);
                                }
                            } else {
                                view.filter.focus_handle(cx).focus(window, cx);
                            }
                        }
                    });
                });
            }
        })
        .detach();
        cx.notify();
    }
}

fn draft_row_position(entries: &[TodoEntry], indices: &[usize], id: &str) -> Option<usize> {
    let mut matches = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.id == id);
    let (index, _) = matches.next()?;
    matches
        .next()
        .is_none()
        .then(|| indices.iter().position(|row| *row == index))
        .flatten()
}

fn draft_reveal_offset(
    viewport: Bounds<Pixels>,
    field: Bounds<Pixels>,
    offset: Point<Pixels>,
    max_offset: Pixels,
) -> Point<Pixels> {
    if viewport.size.height <= Pixels::ZERO || field.size.height <= Pixels::ZERO {
        return offset;
    }
    // A wide tag or note can leave the list scrolled sideways. The editor
    // starts at the row origin, including its field labels and Save button.
    let mut offset = point(Pixels::ZERO, offset.y);
    let adjustment = if field.top() < viewport.top() || field.size.height > viewport.size.height {
        viewport.top() - field.top()
    } else if field.bottom() > viewport.bottom() {
        viewport.bottom() - field.bottom()
    } else {
        return offset;
    };
    offset.y = (offset.y + adjustment).clamp(-max_offset, Pixels::ZERO);
    offset
}

impl TodoView {
    #[inline(never)]
    fn render_draft_fields(
        &self,
        draft: &TodoDraft,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let revision = draft.revision;
        let save_mount = self.mount.clone();
        let cancel_mount = self.mount.clone();
        draft.render_fields(
            blocked,
            self.priority_control(draft, blocked, cx),
            self.note_picker_trigger(draft, blocked, cx),
            Button::new("todo-entry-save")
                .label("Save")
                .small()
                .primary()
                .disabled(blocked)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.save_draft(revision, &save_mount, window, cx);
                })),
            Button::new("todo-entry-cancel")
                .label("Cancel")
                .small()
                .disabled(blocked)
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.cancel_draft(revision, &cancel_mount, window, cx);
                })),
        )
    }
}

impl Render for TodoView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // The prepared editors carry exact transfer receipts. Mounting them before
        // commit allows prepaint to change their scroll state and invalidate the transfer.
        if self
            .transfer
            .as_ref()
            .is_some_and(|transfer| transfer.source_window != self.host.window_id())
        {
            return div()
                .id("todo-view")
                .key_context("TodoViewPane")
                .track_focus(&self.focus)
                .size_full();
        }
        let state = self.owner.lock().ok().and_then(|slot| slot.clone());
        let close = self.mount.clone();
        let rehost = self.mount.clone();
        let escape = self.mount.clone();
        let blocked = self.host_close_blocked();
        let target_popout = !self.popout;
        let rule_color = appearance::to_hsla(appearance::current(cx).palette.control_border);
        let footer = div()
            .flex()
            .flex_shrink_0()
            .gap_1()
            .border_t_1()
            .border_color(rule_color)
            .pt_1()
            .child(
                Button::new("todo-close")
                    .label("Close")
                    .small()
                    .h(px(28.))
                    .disabled(blocked)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if close.is_current() && close.matches(&view.mount) {
                            view.close(window, cx);
                        }
                    })),
            )
            .child(
                Button::new("todo-rehost")
                    .label(if target_popout { "Pop Out" } else { "Dock" })
                    .small()
                    .h(px(28.))
                    .disabled(blocked)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if rehost.is_current() && rehost.matches(&view.mount) {
                            view.request_rehost(target_popout, window, cx);
                        }
                    })),
            );
        let mut panel = div()
            .id("todo-view")
            .key_context("TodoViewPane")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_1()
            .size_full()
            .min_h(px(0.))
            .p_2()
            .capture_action(cx.listener(
                move |view, _: &gpui_kit::base::input::Escape, window, cx| {
                    if escape.is_current()
                        && escape.matches(&view.mount)
                        && view.handle_escape(window, cx, false)
                    {
                        cx.stop_propagation();
                    }
                },
            ))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1()
                    .min_h(px(28.))
                    .child(
                        div().w(px(100.)).flex_shrink_0().child(
                            Select::new(&self.sort_input)
                                .small()
                                .accessibility_label("Sort")
                                .disabled(blocked),
                        ),
                    )
                    .child(Label::new("Sort"))
                    .child(Label::new("Filter"))
                    .child(
                        div().flex_1().min_w(px(72.)).max_w(px(180.)).child(
                            Input::new(&self.filter)
                                .small()
                                .w_full()
                                .aria_label("Filter todos")
                                .readonly(blocked),
                        ),
                    ),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(rule_color)
                    .mt(px(5.))
                    .pt(px(6.))
                    .child(Label::new("Tasks")),
            );
        if let Some(status) = &self.feedback {
            panel = panel.child(Label::new(status.clone()));
        }
        if let Some(status) = &self.geometry_error {
            panel = panel.child(Label::new(status.clone()));
        }
        let owner = match state {
            Some(Ok(owner)) => owner,
            Some(Err(error)) => {
                return panel
                    .child(Label::new(format!("Could not load Todos: {error}")))
                    .child(footer);
            }
            None => return panel.child(Label::new("Loading Todos…")).child(footer),
        };
        let snapshot = owner.snapshot();
        let clear_mount = self.mount.clone();
        let clear_owner = owner.clone();
        let clear_snapshot = snapshot.clone();
        let can_clear = snapshot.actionable && snapshot.entries.iter().any(|entry| entry.done);
        panel = panel.child(
            div().flex().items_center().gap_1().child(
                Button::new("todo-clear-completed")
                    .label("Clear Completed")
                    .small()
                    .danger()
                    .disabled(blocked || !can_clear || self.clear_review.is_some())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.begin_clear_completed(clear_owner.clone(), clear_snapshot.clone(), &clear_mount, window, cx);
                    })),
            ),
        );
        if let Some(review) = self.clear_review.clone() {
            let confirm = review.clone();
            panel = panel.child(
                div().flex().items_center().gap_1()
                    .child(Label::new("Clear completed todos?"))
                    .child(Button::new("todo-clear-confirm").label("Confirm").small().danger()
                        .disabled(blocked)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.finish_clear_completed(&confirm, true, window, cx);
                        })))
                    .child(Button::new("todo-clear-cancel").label("Cancel").small()
                        .disabled(blocked)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.finish_clear_completed(&review, false, window, cx);
                        }))),
            );
        }
        let linked_notes = self.linked_notes_for(&snapshot);
        let filter = self.filter.read(cx).value();
        let sort = self.sort;
        let indices = sorted_todo_indices(&snapshot.entries, &filter, sort);
        if let Some(status) = &snapshot.status {
            panel = panel.child(Label::new(status.clone()));
        }
        let mut rows = div()
            .id("todo-rows")
            .flex()
            .flex_col()
            .gap_1()
            .flex_1()
            .min_h(px(0.))
            .max_h(px(170.))
            .overflow_y_scroll()
            .overflow_x_scroll()
            .track_scroll(&self.rows_scroll)
            .vertical_scrollbar(&self.rows_scroll)
            .horizontal_scrollbar(&self.rows_scroll);
        let draft = self.draft.as_ref();
        let draft_position =
            draft.and_then(|draft| draft_row_position(&snapshot.entries, &indices, draft.id()));
        if let Some(revision) = self.pending_draft_reveal.take()
            && draft.is_some_and(|draft| draft.revision == revision)
        {
            let mount = self.mount.clone();
            let view = cx.entity().downgrade();
            let reveal_owner = owner.clone();
            let reveal_snapshot = snapshot.clone();
            let reveal_filter = filter.clone();
            // Use the painted Text field to keep preceding rows visible when
            // the editor already starts inside the viewport.
            window.on_next_frame(move |window, cx| {
                let _ = view.update(cx, |view, cx| {
                    if !mount.is_current()
                        || !mount.matches(&view.mount)
                        || !view.mounted(window.window_handle().window_id(), view.popout)
                        || view.sort != sort
                        || view.filter.read(cx).value() != reveal_filter
                        || !Arc::ptr_eq(&reveal_snapshot, &reveal_owner.snapshot())
                    {
                        return;
                    }
                    let Some(draft) = view.draft.as_ref().filter(|draft| draft.revision == revision)
                    else {
                        return;
                    };
                    let offset = view.rows_scroll.offset();
                    let target = draft_reveal_offset(
                        view.rows_scroll.bounds(),
                        draft.text_input().read(cx).input_bounds(),
                        offset,
                        view.rows_scroll.max_offset().y,
                    );
                    if target != offset {
                        view.rows_scroll.set_offset(target);
                        cx.notify();
                    }
                });
            });
        }
        for (position, index) in indices.into_iter().enumerate() {
            if let Some(draft) = draft.filter(|_| draft_position == Some(position)) {
                rows = rows.child(self.render_draft_fields(draft, blocked, cx));
                continue;
            }
            let entry = &snapshot.entries[index];
            let action = Action {
                label: format!("{} {}", if entry.done { "[x]" } else { "[ ]" }, entry.text),
                desc: "Todo".into(),
                action: format!("todo:done:{index}"),
                args: None,
            };
            let allowed = !blocked && owner.receipt(&snapshot, &action).is_some();
            let row_snapshot = snapshot.clone();
            let mount = self.mount.clone();
            let weak = cx.entity().downgrade();
            let done = entry.done;
            let can_open_menu = !blocked && !entry.id.trim().is_empty()
                && snapshot.entries.iter().filter(|row| row.id == entry.id).take(2).count() == 1;
            let row_focus = window.use_keyed_state(
                SharedString::from(format!("todo-row-focus-{}-{index}", snapshot.generation)),
                cx,
                |_, cx| cx.focus_handle(),
            ).read(cx).clone();
            let receipt = TodoRowMenuReceipt {
                owner: owner.clone(),
                snapshot: snapshot.clone(),
                id: entry.id.clone(),
                mount: self.mount.clone(),
                filter: filter.clone(),
                sort,
                focus: row_focus.clone(),
            };
            let pointer_receipt = receipt.clone();
            let row_body = self.render_linked_row_text(entry, &receipt, linked_notes.as_deref(), can_open_menu, cx);
            let attachments = self.render_attached_notes(entry, &receipt, linked_notes.as_deref(), can_open_menu, cx);
            let colors = appearance::current(cx).palette;
            rows = rows.child(
                div()
                    .id(SharedString::from(format!(
                        "todo-row-{}-{index}",
                        snapshot.generation
                    )))
                    .flex().flex_col().min_h(px(28.)).flex_shrink_0()
                    .self_start().min_w_full()
                    .track_focus(&row_focus)
                    .tab_stop(can_open_menu)
                    .on_mouse_down(MouseButton::Right, cx.listener(move |view, event: &MouseDownEvent, window, cx| {
                        if can_open_menu && view.open_row_menu(pointer_receipt.clone(), event.position, window, cx) {
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    }))
                    .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                        let modifiers = event.keystroke.modifiers;
                        let key = event.keystroke.key.as_str();
                        if !can_open_menu || event.is_held || !receipt.focus.is_focused(window)
                            || modifiers.control || modifiers.alt || modifiers.platform
                            || !((key == "f10" && modifiers.shift) || (key == "menu" && !modifiers.shift))
                        {
                            return;
                        }
                        let Some(bounds) = view.rows_scroll.bounds_for_item(position) else { return; };
                        let viewport = view.rows_scroll.bounds();
                        let bounds = bounds + view.rows_scroll.offset();
                        if !bounds.intersects(&viewport) {
                            return;
                        }
                        let visible = bounds.intersect(&viewport);
                        let origin = point(visible.left(), (bounds.top() + px(28.)).min(visible.bottom()));
                        if view.open_row_menu(receipt.clone(), origin, window, cx) {
                            window.prevent_default();
                            cx.stop_propagation();
                        }
                    }))
                    .child(div().flex().items_center().min_h(px(28.)).px(px(4.)).gap(px(14.))
                    .child(
                        Checkbox::new(SharedString::from(format!(
                            "todo-toggle-{}-{index}",
                            snapshot.generation
                        )))
                        .accessibility_label(format!("Complete {}", entry.text))
                        .checked(entry.done)
                        .disabled(!allowed)
                        .on_change(move |state, _, window, app| {
                            let _ = weak.update(app, |view, cx| {
                                if (state == CheckboxState::Checked) != done
                                    && mount.is_current()
                                    && mount.matches(&view.mount)
                                {
                                    view.toggle(row_snapshot.clone(), action.clone(), window, cx);
                                }
                            });
                        })
                        .child(CheckboxIndicator::new().checked(done)
                            .size(px(16.)).rounded(px(3.)).border_1()
                            .border_color(appearance::to_hsla(colors.control_border))
                            .text_xs().child(if done { "✓" } else { "" })),
                    )
                    .child(row_body))
                    .children(attachments),
            );
        }
        if draft_position.is_none()
            && let Some(draft) = draft
        {
            rows = rows.child(self.render_draft_fields(draft, blocked, cx));
        }
        panel
            .child(rows)
            .child(footer)
            .children(self.render_note_picker())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CheckedTodoEdit, CheckedTodoOwner, TodoEntry, current_provider, draft_reveal_offset,
        draft_row_position, todo_search_rows, project_pinned_todos, pinned_todo_navigation,
    };
    use super::super::search_providers;
    use gpui_kit::{Bounds, point, px, size};
    use std::collections::HashSet;
    use std::sync::Arc;

    #[test]
    fn clear_completed_reviews_full_snapshot_and_cancel_does_not_write() {
        use multi_launcher::platform::app_data::AppDataRoot;
        use multi_launcher::plugins::todo::{TODO_FILE, sorted_todo_indices, TodoSortMode};
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let path = dir.path().join(TODO_FILE);
        let bytes = br#"[{"id":"a","text":"Visible","done":true},{"id":"b","text":"Hidden","done":true},{"id":"c","text":"Keep","done":false}]"#;
        std::fs::write(&path, bytes).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let snapshot = owner.snapshot();
        let mount_owner = super::utility_mount::MountOwner::default();
        let mount = mount_owner.attach();
        let review = super::TodoClearReview::new(owner.clone(), snapshot.clone(), mount.clone(), Arc::new(|| true)).unwrap();
        assert_eq!(sorted_todo_indices(&snapshot.entries, "Visible", TodoSortMode::Priority).len(), 1);
        assert_eq!(review.reviewed.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert!(review.current(&owner, &mount));
        drop(review);
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), bytes.as_slice());
        let review = super::TodoClearReview::new(owner.clone(), snapshot.clone(), mount.clone(), Arc::new(|| true)).unwrap();
        let cleared = owner.clear_completed_checked(&snapshot, &review.reviewed, || true).unwrap();
        assert_eq!(cleared.entries.iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["c"]);
        assert!(!review.current(&owner, &mount));
        owner.shutdown();
    }

    #[test]
    fn clear_completed_rejects_retired_mount_membership_and_changed_file() {
        use multi_launcher::platform::app_data::AppDataRoot;
        use multi_launcher::plugins::todo::TODO_FILE;
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let path = dir.path().join(TODO_FILE);
        std::fs::write(&path, br#"[{"id":"a","text":"Done","done":true}]"#).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let snapshot = owner.snapshot();
        let mount_owner = super::utility_mount::MountOwner::default();
        let mount = mount_owner.attach();
        let review = super::TodoClearReview::new(owner.clone(), snapshot.clone(), mount.clone(), Arc::new(|| false));
        assert!(review.is_none());
        let review = super::TodoClearReview::new(owner.clone(), snapshot.clone(), mount.clone(), Arc::new(|| true)).unwrap();
        mount_owner.retire();
        assert!(!review.current(&owner, &mount));
        let changed = br#"[{"id":"a","text":"Changed","done":true}]"#;
        std::fs::write(&path, changed).unwrap();
        assert!(owner.clear_completed_checked(&snapshot, &review.reviewed, || true).is_err());
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), changed.as_slice());
        owner.shutdown();
    }

    #[test]
    fn todo_membership_transition_revokes_retained_effects() {
        let epoch = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let first = super::todo_membership_guard(epoch.clone(), true);
        let disabled = super::todo_membership_guard(epoch.clone(), false);
        assert!(first());
        assert!(!disabled());
        epoch.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
        assert!(!first());
        let restored = super::todo_membership_guard(epoch, true);
        assert!(restored());
        assert!(!first());
        assert!(!disabled());
    }

    #[test]
    fn gesture_todo_open_requires_exact_rank_row_membership_and_snapshot() {
        use super::super::{LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        use multi_launcher::platform::app_data::AppDataRoot;
        use multi_launcher::plugins::todo::{CheckedTodoEdit, TODO_FILE};
        use std::sync::atomic::{AtomicU64, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        std::fs::write(dir.path().join(TODO_FILE), br#"[
            {"id":"a","text":"Review","done":false},
            {"id":"b","text":"Review","done":false}
        ]"#).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let epoch = Arc::new(AtomicU64::new(4));
        let mut rows = todo_search_rows(owner.clone(), "Review");
        assert_eq!(rows.len(), 2);
        for (_, entry) in &mut rows { entry.bind_membership(&epoch, 4); }
        let make = |(action, entry): &(multi_launcher::actions::Action, super::TodoSearchEntry)| LauncherSearchResult {
            action: action.clone(), origin: LauncherResultOrigin::TodoEdit(entry.clone()),
            display_label: None, hide_description: false,
        };
        let first = make(&rows[0]);
        let second = make(&rows[1]);
        let mut results = LauncherSearchResults {
            generation: 7, query: "todo edit Review".into(),
            actions: vec![first.clone(), second.clone()], ..Default::default()
        };
        let check = |results: &LauncherSearchResults, query, row: &LauncherSearchResult, generation| {
            super::gesture_todo_row_current(results, query, row, generation).is_some()
        };
        assert!(check(&results, "todo edit Review", &first, 7));
        assert!(!check(&results, "todo edit Review", &second, 7));
        assert!(!check(&results, "todo edit Review", &first, 8));
        assert!(!check(&results, "todo edit Other", &first, 7));
        let mut forged = first.clone();
        forged.origin = second.origin.clone();
        results.actions[0] = forged.clone();
        assert!(!check(&results, "todo edit Review", &forged, 7));
        results.actions[0] = first.clone();
        epoch.fetch_add(1, Ordering::AcqRel);
        assert!(!check(&results, "todo edit Review", &first, 7));
        epoch.store(4, Ordering::Release);
        let entry = &rows[0].1;
        let basis = owner.edit_basis(&entry.snapshot, &entry.id).unwrap();
        owner.edit(&basis, &CheckedTodoEdit { text: "Changed".into(), priority: 0, tags: "".into() }, || true).unwrap();
        assert!(!check(&results, "todo edit Review", &first, 7));
        owner.shutdown();
    }

    #[test]
    fn gesture_todo_rollback_preserves_newer_views_and_mounts() {
        assert!(super::provisional_todo_can_restore(1, Some(1), false, true));
        assert!(!super::provisional_todo_can_restore(1, None, false, true));
        assert!(!super::provisional_todo_can_restore(1, Some(2), false, true));
        assert!(!super::provisional_todo_can_restore(1, Some(1), true, true));
        assert!(!super::provisional_todo_can_restore(1, Some(1), false, false));
    }

    #[test]
    fn todo_entry_inline_position_uses_visible_unique_identity_after_reorder() {
        let row = |id: &str| TodoEntry {
            id: id.to_owned(),
            text: id.to_owned(),
            done: false,
            priority: 0,
            tags: Vec::new(),
            entity_refs: Vec::new(),
        };
        let entries = [row("second"), row("first")];
        assert_eq!(draft_row_position(&entries, &[1, 0], "second"), Some(1));
        assert_eq!(draft_row_position(&entries, &[1], "second"), None);
        let entries = [row("second"), row("second")];
        assert_eq!(draft_row_position(&entries, &[0], "second"), None);
    }

    #[test]
    fn todo_draft_reveal_preserves_visible_text_and_scrolls_only_as_needed() {
        let bounds = |top, height| Bounds::new(point(px(0.), px(top)), size(px(180.), px(height)));
        let viewport = bounds(100., 80.);
        let reveal = |top, height, offset| {
            draft_reveal_offset(viewport, bounds(top, height), point(px(0.), px(offset)), px(60.)).y
        };
        assert_eq!(reveal(132., 24., 0.), px(0.));
        assert_eq!(reveal(132., 24., -10.), px(-10.));
        assert_eq!(reveal(165., 24., -10.), px(-19.));
        assert_eq!(reveal(95., 24., -10.), px(-5.));
        assert_eq!(reveal(95., 24., -2.), px(0.));
        assert_eq!(reveal(170., 24., -55.), px(-60.));
        assert_eq!(reveal(110., 90., -10.), px(-20.));
    }

    #[test]
    fn todo_draft_reveal_restores_row_origin_after_horizontal_scroll() {
        let viewport = Bounds::new(point(px(40.), px(100.)), size(px(320.), px(80.)));
        let field = Bounds::new(point(px(-60.), px(132.)), size(px(260.), px(24.)));
        let offset = point(px(-140.), px(-10.));
        assert_eq!(
            draft_reveal_offset(viewport, field, offset, px(60.)),
            point(px(0.), px(-10.))
        );
        assert_eq!(draft_reveal_offset(viewport, Bounds::default(), offset, px(60.)), offset);
    }

    #[test]
    fn view_route_requires_exact_stock_action_and_direct_search() {
        let action = multi_launcher::plugins::todo::todo_view_action();
        assert!(current_provider("ToDo view", &action, None, None));
        assert!(!current_provider("todo list", &action, None, None));
        assert!(!current_provider(
            "todo view",
            &action,
            Some(&HashSet::new()),
            None
        ));
        let mut forged = action.clone();
        forged.label.push('!');
        assert!(!current_provider("todo view", &forged, None, None));
    }

    #[test]
    fn todo_edit_search_keeps_duplicate_labels_bound_to_unique_current_ids() {
        use multi_launcher::platform::app_data::AppDataRoot;
        use multi_launcher::plugins::todo::{TODO_FILE, todo_edit_filter};

        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let path = dir.path().join(TODO_FILE);
        std::fs::write(&path, r#"[
            {"id":"a","text":"Review package","done":false,"priority":1,"tags":["Home"]},
            {"id":"b","text":"Review package","done":false,"priority":2,"tags":["Home"]},
            {"id":"ambiguous","text":"Review package","done":false},
            {"id":"ambiguous","text":"Another task","done":true},
            {"id":"","text":"Review package","done":false}
        ]"#).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let slot: search_providers::TodoOwnerSlot = Arc::new(std::sync::Mutex::new(Some(Ok(owner.clone()))));
        let pinned = project_pinned_todos(&slot, "todo edit Review package");
        assert_eq!(pinned.len(), 2);
        assert_eq!(pinned[0].1, todo_search_rows(owner.clone(), "Review package")[0].1);
        assert!(project_pinned_todos(&slot, "todo rm 0").is_empty());
        assert_eq!(pinned_todo_navigation("todo view"), vec![multi_launcher::plugins::todo::todo_view_action()]);
        assert!(project_pinned_todos(&Default::default(), "todo edit Review").is_empty());
        let filter = todo_edit_filter("  ToDo edit Review package ").unwrap();
        let rows = todo_search_rows(owner.clone(), filter);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].0.label, "[ ] Review package");
        assert_eq!(rows[0].0.label, rows[1].0.label);
        assert_eq!(rows[0].0.desc, "Todo");
        assert_eq!(rows[0].1.id, "a");
        assert_eq!(rows[1].1.id, "b");
        assert_ne!(rows[0].1, rows[1].1);
        let tagged = todo_search_rows(owner.clone(), "#HOME");
        assert_eq!(tagged[0].1.id, "b");
        assert_eq!(tagged[1].1.id, "a");
        assert!(todo_search_rows(owner.clone(), "@").is_empty());

        let first = &rows[0].1;
        let second = &rows[1].1;
        let basis = owner.edit_basis(&second.snapshot, &second.id).unwrap();
        assert_eq!(basis.entry().priority, 2);
        owner.edit(
            &basis,
            &CheckedTodoEdit { text: "Reviewed package".into(), priority: 2, tags: "Home".into() },
            || true,
        ).unwrap();
        assert!(!Arc::ptr_eq(&pinned[0].1.snapshot, &owner.snapshot()));
        assert!(owner.edit_basis(&first.snapshot, &first.id).is_none());
        assert!(owner.edit_basis(&second.snapshot, &second.id).is_none());
        assert_eq!(owner.edit_basis(&owner.snapshot(), "a").unwrap().entry().priority, 1);
        owner.shutdown();

        std::fs::write(&path, r#"[
            {"id":"b","text":"Review package","done":false,"priority":2},
            {"id":"a","text":"Review package","done":false,"priority":1}
        ]"#).unwrap();
        let replacement = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let reordered = todo_search_rows(replacement.clone(), filter);
        assert_eq!(rows[0].0, reordered[0].0);
        assert_eq!(reordered[0].1.id, "b");
        assert_ne!(rows[0].1, reordered[0].1);
        assert!(replacement.edit_basis(&first.snapshot, &first.id).is_none());
        replacement.shutdown();
    }
}

fn todo_membership_guard(epoch: Arc<AtomicU64>, enabled: bool) -> Arc<dyn Fn() -> bool + Send + Sync> {
    let revision = epoch.load(Ordering::Acquire);
    Arc::new(move || enabled && epoch.load(Ordering::Acquire) == revision)
}

impl RootWindow {
    pub(super) fn todo_membership_enabled(&self) -> bool {
        !self.plugin_membership_uncertain && self.plugin_membership_pending.is_none_or(|plugin| plugin.id() != "todo")
            && self.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("todo"))
    }

    pub(super) fn todo_membership_guard(&self) -> Arc<dyn Fn() -> bool + Send + Sync> {
        todo_membership_guard(self.todo_membership_epoch.clone(), self.todo_membership_enabled())
    }

    pub(super) fn todo_edit_search_enabled(&self) -> bool {
        self.todo_membership_enabled() && super::todo_links::enabled(self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    pub(super) fn gesture_todo_open_current(
        &self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App,
    ) -> Option<TodoSearchEntry> {
        if !self.todo_edit_search_enabled() || self.plugin_membership_uncertain
            || self.plugin_editor.as_ref().is_some_and(|editor| editor.read(cx).pending)
        { return None; }
        let entry = gesture_todo_row_current(&self.launcher_results, query, row, generation)?;
        entry.is_current(self).then_some(entry)
    }

    pub(super) fn project_todo_edit_rows(
        &self,
        query: &str,
    ) -> Vec<(Action, TodoSearchEntry)> {
        if !self.todo_edit_search_enabled() {
            return Vec::new();
        }
        let effective = multi_launcher::common::query::split_action_filters(query).0;
        let Some(filter) = multi_launcher::plugins::todo::todo_edit_filter(&effective) else {
            return Vec::new();
        };
        self.todo_owner.lock().ok().and_then(|slot| slot.clone())
            .and_then(Result::ok)
            .map_or_else(Vec::new, |owner| {
                let revision = self.todo_membership_epoch.load(Ordering::Acquire);
                let mut rows = todo_search_rows(owner, filter);
                for (_, entry) in &mut rows { entry.bind_membership(&self.todo_membership_epoch, revision); }
                rows
            })
    }

    pub(super) fn start_todo_wake(&mut self, cx: &mut Context<Self>) {
        let wake = self.todo_wake.clone();
        cx.spawn(async move |root, cx| {
            while wake.wait().await {
                if root
                    .update(cx, |root, cx| {
                        root.refresh_dashboard_context_links(cx);
                        root.note_editors.refresh_backlinks(cx);
                        root.note_editors.refresh_preview_todos(&root.todo_owner, cx);
                        if let Some(view) = &root.todo_list_view {
                            view.update(cx, |_, cx| cx.notify());
                        }
                        if let Some(view) = &root.todo_view {
                            view.update(cx, |_, cx| cx.notify());
                        }
                        let query = root.query.read(cx).value().to_string();
                        let direct_edit = root.todo_edit_search_enabled()
                            && (multi_launcher::plugins::todo::todo_edit_filter(
                                &multi_launcher::common::query::split_action_filters(&query).0,
                            ).is_some() || super::todo_add::management_query(&query));
                        let mentions = root.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("notes"))
                            && multi_launcher::settings::provider_search_capability_enabled(root.enabled_capabilities.as_ref(), "notes")
                            && super::search_providers::note_mentions_query(
                                &multi_launcher::common::query::split_action_filters(&query).0,
                            );
                        if direct_edit || mentions || (root.todo_edit_search_enabled()
                            && super::todo_links::is_query(&query))
                            || (root.direct_todo_link_enabled() && super::todo_links::direct_query(&query))
                            || (omni_search::is_omni_query(&query)
                            && root.omni_search_enabled()
                            && root.search_catalog.providers.omni.settings().include_todos
                            && !root.external_launch.defer_notes_wake_for_omni())
                        {
                            root.refresh_launcher_results_with_viewport(query, false, cx);
                        }
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }
    pub(super) fn open_todo_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.open_todo_view_with(None, window, cx);
    }

    pub(super) fn open_todo_view_checked(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !navigation_admitted(
            self.root_window == Some(window.window_handle()),
            self.native_window.is_some_and(|native| checked_native_window(window) == Ok(Some(native))
                && current_foreground_identity() == Some(native.identity)),
            self.external_owner_is_current(window.focused(cx).as_ref(), window, cx),
            window.is_window_active(), !window.has_active_prompt() && !window.has_active_dialog(cx),
            !self.restart_admission.is_fenced(),
        ) { return false; }
        self.open_todo_view_with(None, window, cx)
    }

    pub(super) fn present_dashboard_todo(
        &mut self,
        owner: Arc<CheckedTodoOwner>,
        snapshot: Arc<CheckedTodoSnapshot>,
        basis: CheckedTodoEditBasis,
        permit: EffectPermit,
        origin_current: impl Fn(&RootWindow, bool, &App) -> bool + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.present_dashboard_todo_with_query(owner, snapshot, basis, permit, origin_current, None, window, cx);
    }

    pub(super) fn present_dashboard_todo_with_query(
        &mut self,
        owner: Arc<CheckedTodoOwner>,
        snapshot: Arc<CheckedTodoSnapshot>,
        basis: CheckedTodoEditBasis,
        permit: EffectPermit,
        origin_current: impl Fn(&RootWindow, bool, &App) -> bool + 'static,
        query_override: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let replacement_query = query_override.or_else(|| Some(format!("todo edit {}", basis.entry().text)));
        let entry = TodoEntryHandoff {
            owner, snapshot, basis, permit, origin_current: std::rc::Rc::new(origin_current),
            replacement_query, gesture: None,
        };
        self.open_todo_view_with(Some(entry), window, cx);
    }

    pub(super) fn present_search_todo(
        &mut self,
        entry: TodoSearchEntry,
        generation: u64,
        index: usize,
        search_epoch: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !entry.is_current(self) {
            return;
        }
        let Some(basis) = entry.owner.edit_basis(&entry.snapshot, &entry.id) else {
            return;
        };
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let source = entry.clone();
        let handoff = TodoEntryHandoff {
            owner: entry.owner,
            snapshot: entry.snapshot,
            basis,
            permit,
            replacement_query: None,
            gesture: None,
            origin_current: std::rc::Rc::new(move |root, _, cx| {
                root.search_command_epoch == search_epoch
                    && source.is_current(root)
                    && root.launcher_results.resolve_result(
                        generation, index, &root.query.read(cx).value(),
                    ).is_some_and(|row| {
                        matches!(row.origin, LauncherResultOrigin::TodoEdit(current) if current == source)
                    })
            }),
        };
        self.open_todo_view_with(Some(handoff), window, cx);
    }

    /// Open a checked context-menu edit without replacing the launcher query.
    pub(super) fn present_context_todo(
        &mut self,
        owner: Arc<CheckedTodoOwner>,
        snapshot: Arc<CheckedTodoSnapshot>,
        basis: CheckedTodoEditBasis,
        permit: EffectPermit,
        origin_current: impl Fn(&RootWindow, bool, &App) -> bool + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let handoff = TodoEntryHandoff {
            owner, snapshot, basis, permit, origin_current: std::rc::Rc::new(origin_current),
            replacement_query: None, gesture: None,
        };
        self.open_todo_view_with(Some(handoff), window, cx);
    }

    pub(super) fn present_gesture_todo(
        &mut self, entry: TodoSearchEntry, receipt: Arc<super::gesture_query::GestureTodoOpenReceipt>,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !receipt.claim_presentation(self, window, cx) || !entry.is_current(self) { return; }
        let Some(basis) = entry.owner.edit_basis(&entry.snapshot, &entry.id) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let origin = receipt.clone();
        let handoff = TodoEntryHandoff {
            owner: entry.owner, snapshot: entry.snapshot, basis, permit, replacement_query: None,
            origin_current: std::rc::Rc::new(move |root, _, cx| origin.root_current(root, cx)),
            gesture: Some(receipt),
        };
        self.open_todo_view_with(Some(handoff), window, cx);
    }

    pub(super) fn present_radial_todo(
        &mut self,
        entry: TodoSearchEntry,
        current: Arc<dyn Fn() -> bool + Send + Sync>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !current() || !entry.is_current(self) { return; }
        let Some(basis) = entry.owner.edit_basis(&entry.snapshot, &entry.id) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let query = self.query.read(cx).value().to_string();
        let source = entry.clone();
        let handoff = TodoEntryHandoff {
            owner: entry.owner, snapshot: entry.snapshot, basis, permit, replacement_query: None, gesture: None,
            origin_current: std::rc::Rc::new(move |root, _, cx| {
                current() && source.is_current(root) && root.query.read(cx).value().as_str() == query
            }),
        };
        self.open_todo_view_with(Some(handoff), window, cx);
    }

    fn open_todo_view_with(
        &mut self,
        mut handoff: Option<TodoEntryHandoff>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let gesture = handoff.as_ref().and_then(|entry| entry.gesture.clone());
        if gesture.as_ref().is_some_and(|source| !source.presentation_current(self, window, cx)) { return false; }
        if (handoff.is_none() && !self.todo_membership_enabled()) || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return false;
        }
        let Some(native) = self
            .native_window
            .filter(|native| current_foreground_identity() == Some(native.identity))
        else {
            return false;
        };
        if self.todo_popup.is_some() {
            return if let Some(TodoEntryHandoff { owner, snapshot, basis, permit, origin_current, replacement_query, gesture }) = handoff {
                let source_query = self.query.read(cx).value();
                let root = cx.weak_entity();
                let source = window.window_handle();
                let activation_origin = origin_current.clone();
                let issued_query = source_query.clone();
                self.reveal_hosted_popup_if_with_source::<TodoView>(
                    window,
                    cx,
                    gesture.is_some(),
                    move |root, cx| {
                        root.query.read(cx).value() == issued_query
                            && activation_origin(
                                root, current_foreground_identity() == Some(native.identity), cx,
                            )
                    },
                    move |view, window, cx| {
                        let Some(native) = view.native else { return; };
                        if let Some(source) = &gesture
                            && (!view.gesture_destination_current(source, window, cx)) { return; }
                        if !view.install_handoff_entry(&owner, &snapshot, basis, window, cx) {
                            return;
                        }
                        let Some(query) = replacement_query else { return; };
                        let destination = window.window_handle().window_id();
                        let view_id = cx.entity().entity_id();
                        let mount = view.mount.clone();
                        let draft_epoch = view.draft_epoch;
                        cx.spawn(async move |_, cx| {
                            let Some(root) = root.upgrade() else { return; };
                            let _ = update_kit_window_content(source, &root, cx, |root, window, cx| {
                                // Activating Todo revokes Dashboard input actions on the launcher.
                                // The exact installed destination now owns the accepted handoff.
                                if !root.restart_admission.is_fenced()
                                    && root.query.read(cx).value() == source_query
                                    && origin_current(root, false, cx)
                                    && current_foreground_identity() == Some(native.identity)
                                    && root.todo_popup.as_ref().is_some_and(|popup| {
                                        popup.window.window_id() == destination
                                            && popup.native == Some(native)
                                            && checked_hash_popup_visible(native)
                                    })
                                    && root.todo_view.as_ref().is_some_and(|entity| {
                                        let view = entity.read(cx);
                                        entity.entity_id() == view_id
                                            && !view.rehosting
                                            && view.mounted(destination, true)
                                            && view.mount.matches(&mount)
                                            && view.draft_epoch == draft_epoch
                                    })
                                {
                                    let _permit = permit;
                                    if query_set_outcome_text(&CommandOutcome::query(query.clone())).is_some() {
                                        root.set_launcher_query_and_local_focus(query, false, window, cx);
                                    }
                                }
                            });
                        }).detach();
                    },
                )
            } else {
                self.reveal_todo_popup_checked(window, cx, |_, _| true, |view, window, cx| {
                    <TodoView as utility_host::HostedUtility>::focus(view, window, cx);
                })
            };
        }
        if self
            .todo_retiring
            .iter()
            .any(|window| window.native_window.is_none_or(native_window_is_valid))
        {
            self.launcher_search_error = Some(WAIT.into());
            cx.notify();
            return false;
        }
        let prefers_popup = multi_launcher::settings::UtilityToolKey::parse("todo-view")
            .ok().is_some_and(|key| self.utility_presentations.preference(key)
                == Some(multi_launcher::settings::RememberedPresentation::Popout));
        let provisional = if gesture.is_some() && prefers_popup
            && self.todo_view.as_ref().is_none_or(|view| !view.read(cx).open) {
            let Some(focus) = window.focused(cx) else { return false; };
            Some((self.todo_view.take(), focus))
        } else { None };
        let provisional_focus = provisional.as_ref().map(|(_, focus)| focus.clone());
        let view = match self.todo_view.clone() {
            Some(view) if view.read(cx).open => {
                if !view.read(cx).rehosting {
                    if let Some(entry) = handoff.take() {
                        if !self.install_docked_todo_handoff(&view, entry, window, cx) && gesture.is_some() { return false; }
                    }
                    self.raise_todo_workspace(window, cx);
                    return true;
                }
                return false;
            }
            Some(view) => {
                view.update(cx, |view, cx| {
                    view.reopen(native, window, cx);
                    cx.notify();
                });
                view
            }
            None => {
                let root = cx.entity().downgrade();
                let owner = self.todo_owner.clone();
                let visibility = self.root_visibility.clone();
                let admission = self.restart_admission.clone();
                let view = cx.new(|cx| {
                    TodoView::new(root, owner, Some(native), visibility, admission, window, cx)
                });
                self.todo_view = Some(view.clone());
                view
            }
        };
        if let Some((previous, focus)) = provisional {
            let source = gesture.as_ref().unwrap().clone();
            let host = window.window_handle();
            view.update(cx, |view, cx| {
                view.provisional_gesture = Some(ProvisionalTodoOpen {
                    owner: cx.entity().entity_id(), previous, source, focus, host,
                });
            });
        }
        if let Some(entry) = handoff {
            if !self.install_docked_todo_handoff(&view, entry, window, cx) && gesture.is_some() {
                view.update(cx, |view, cx| view.settle_gesture_open(cx));
                return false;
            }
        }
        // A cold gesture remains unpublished on the launcher until Pop Out commits.
        if provisional_focus.is_none() { self.raise_todo_workspace(window, cx); }
        if prefers_popup {
            let gesture_is_provisional = provisional_focus.is_some();
            let focus = provisional_focus.unwrap_or_else(|| {
                let view = view.read(cx);
                match (&view.draft, view.resume_draft_focus) {
                    (Some(draft), Some(0)) => draft.text_input().focus_handle(cx),
                    _ => view.filter.focus_handle(cx),
                }
            });
            let origin = utility_host::ColdUtilityOrigin {
                host: window.window_handle(),
                native,
                focus,
                revision: self
                    .root_visibility
                    .request_revision
                    .load(Ordering::Acquire),
            };
            let source = view.update(cx, |view, _| {
                view.rehosting = true;
                view.mount.clone()
            });
            // The cold-origin check must reopen the launcher window. Run it
            // after this activation callback releases its Window borrow.
            cx.spawn(async move |root, cx| {
                let _ = root.update(cx, |root, cx| {
                    root.start_todo_rehost(true, None, source, Some(origin), cx);
                    if gesture_is_provisional {
                        view.update(cx, |view, cx| {
                            if !view.rehosting && !view.popout { view.settle_gesture_open(cx); }
                        });
                    }
                });
            })
            .detach();
        }
        cx.notify();
        true
    }

    fn install_docked_todo_handoff(
        &mut self,
        view: &Entity<TodoView>,
        entry: TodoEntryHandoff,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if entry.gesture.as_ref().is_some_and(|source| !source.presentation_current(self, window, cx)) { return false; }
        let TodoEntryHandoff { owner, snapshot, basis, permit, replacement_query, .. } = entry;
        let installed = view.update(cx, |view, cx| view.install_handoff_entry(&owner, &snapshot, basis, window, cx));
        if installed && let Some(query) = replacement_query {
            let _ = self.apply_query_set_outcome(CommandOutcome::query(query), permit, window, cx);
        }
        installed
    }

    pub(super) fn todo_scroll_item(&self, id: WindowId, cx: &App) -> usize {
        self.clipboard_scroll_item(id, cx)
            + usize::from(
                self.clipboard_history
                    .as_ref()
                    .is_some_and(|v| v.read(cx).is_mounted_in(id, false)),
            )
            + usize::from(self.snippet_fill.as_ref().is_some_and(|v| v.read(cx).open))
            + usize::from(
                self.file_lock_view
                    .as_ref()
                    .is_some_and(|v| v.read(cx).is_mounted_in(id, false)),
            )
            + usize::from(
                self.duplicate_finder_view
                    .as_ref()
                    .is_some_and(|v| v.read(cx).open),
            )
    }
}
