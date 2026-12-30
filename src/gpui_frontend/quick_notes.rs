//! Retained Quick Notes, using the canonical note cache and checked writer.
use super::*;
mod jump;
mod popup;
use jump::Control as JumpControl;
use multi_launcher::launcher::jump_mode::TargetKind as JumpKind;
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::plugins::note::{self, Note, NotePlugin, QuickNoteDraft, QuickNoteWrite};
use multi_launcher::plugins::todo::{TODO_FILE, TodoEntry, load_todos_or_last_good};

struct NoteReservation { flag: Arc<AtomicBool>, committed: bool }
impl NoteReservation {
    fn acquire(flag: Arc<AtomicBool>) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).ok()?;
        Some(Self { flag, committed: false })
    }
    fn commit(&mut self) { self.committed = true; }
}
impl Drop for NoteReservation {
    fn drop(&mut self) { if !self.committed { self.flag.store(false, Ordering::Release); } }
}

pub(super) const WAIT: &str = "Save or Cancel the Quick Notes draft before closing.";

fn transfer_error_feedback(error: TextareaTransferError) -> String {
    match error {
        TextareaTransferError::CompositionActive => "Finish the active Quick Notes composition before changing windows.".to_owned(),
        TextareaTransferError::NonPlainTextContent => "Quick Notes contains protected input that cannot move between windows.".to_owned(),
        TextareaTransferError::TextMismatch => "Quick Notes text changed while preparing the new window. Try again.".to_owned(),
        TextareaTransferError::StaleReceipt => "Quick Notes changed while preparing the new window. Try again.".to_owned(),
    }
}

fn notes_owner_needed(
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
    include_notes: bool,
    dashboard: bool,
) -> bool {
    enabled.is_none_or(|plugins| plugins.contains("notes"))
        || (include_notes && enabled.is_none_or(|plugins| plugins.contains("omni_search")))
        || dashboard
        || super::link_search::provider_enabled(enabled, capabilities)
        || super::todo_links::enabled(enabled, capabilities)
}

fn notes_wake_reprojects(query: &str, omni_allowed: bool, link_allowed: bool) -> bool {
    let effective = multi_launcher::common::query::split_action_filters(query).0;
    let first = effective.split_whitespace().next().unwrap_or("");
    first.eq_ignore_ascii_case("note")
        || first.eq_ignore_ascii_case("notes")
        || (omni_allowed && super::omni_search::is_omni_query(query))
        || (link_allowed && super::link_search::needs_note_snapshot(&effective))
}

pub(super) fn refresh_from_notes_wake(
    view: &Entity<QuickNotesView>,
    cx: &mut App,
) {
    view.update(cx, |view, cx| view.refresh(cx));
}

// A watcher wake can insert Templates into an already navigable bare menu.
// Only carry the selected command across this synchronous republication.
struct BareNotesSelection {
    query: String,
    action: Action,
}

impl BareNotesSelection {
    fn capture(results: &LauncherSearchResults, query: &str) -> Option<Self> {
        if results.query != query
            || !super::search_providers::bare_notes_query(
                &multi_launcher::common::query::split_action_filters(query).0,
            )
        {
            return None;
        }
        let row = results.actions.get(results.selected?)?;
        matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "notes")
            .then(|| Self { query: query.to_owned(), action: row.action.clone() })
    }

    fn index(&self, results: &LauncherSearchResults) -> Option<usize> {
        if self.query != results.query {
            return None;
        }
        results.actions.iter().position(|row| {
            matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "notes")
                && row.action == self.action
        })
    }
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let effective = multi_launcher::common::query::split_action_filters(query).0;
    super::search_providers::bare_notes_query(&effective)
        && enabled.is_none_or(|set| set.contains("notes"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "notes")
        && *action == note::quick_notes_action()
        && super::search_providers::search_routed(
            [&super::search_providers::QuickNotesBare::default()
                as &dyn multi_launcher::plugin::Plugin],
            query,
            enabled,
            capabilities,
        )
        .into_iter()
        .any(|(name, row)| name == "notes" && row == *action)
}

fn gesture_quick_notes_row_current(results: &LauncherSearchResults, query: &str, row: &LauncherSearchResult,
    generation: u64, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    results.resolve_result(generation, 0, query).is_some_and(|first| first == *row
        && matches!(&first.origin, LauncherResultOrigin::Provider(name) if name == "notes")
        && current_provider(query, &first.action, enabled, caps))
}

#[derive(Debug, PartialEq, Eq)]
enum NotesOwnerReadiness { Ready, Pending, Failed }

fn notes_owner_readiness(ready: bool, started: bool) -> NotesOwnerReadiness {
    if ready { NotesOwnerReadiness::Ready }
    else if started { NotesOwnerReadiness::Pending }
    else { NotesOwnerReadiness::Failed }
}

#[cfg(any(windows, test))]
fn notes_reveal_current(mount: &utility_mount::MountReceipt, activation: &AtomicU64, attempt: u64) -> bool {
    mount.is_current() && activation.load(Ordering::Acquire) == attempt
}

fn gesture_owns_notes_mount(owned: &utility_mount::MountReceipt, current: &utility_mount::MountReceipt) -> bool {
    owned.is_current() && owned.matches(current)
}

#[derive(Clone)]
struct Row {
    note: Note,
    search: String,
    preview: String,
    backlinks: usize,
    checkboxes: usize,
}

impl Row {
    fn hover_text(&self) -> &str {
        if self.preview.is_empty() { &self.note.content } else { &self.preview }
    }

    // A snapshot can outlive a Settings change, including while a draft
    // defers reloading. Only the counts belong to the snapshot.
    fn metadata(&self, show_backlinks: bool) -> String {
        note::quick_note_metadata(&self.note, show_backlinks.then_some(self.backlinks), self.checkboxes)
    }
}

pub(super) const FLOATING_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 360.0,
    height: 240.0,
};
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 200.0,
    height: 150.0,
};

fn floating_workspace_key(
    mount: &utility_mount::MountReceipt,
) -> floating_workspace::FloatingWindowKey {
    floating_workspace::FloatingWindowKey::QuickNotes(
        floating_workspace::QuickNotesWindowId(mount.owner_identity()),
    )
}

fn floating_mount_identity(
    mount: &utility_mount::MountReceipt,
) -> floating_workspace::MountIdentity {
    floating_workspace::MountIdentity {
        generation: mount.generation(),
        session_epoch: mount.owner_identity(),
    }
}

fn close_shortcut(key: &str, modifiers: Modifiers) -> bool {
    key == "w" && modifiers == (Modifiers { control: true, ..Modifiers::default() })
}

fn browse_list(count: usize) -> ListState {
    ListState::new(count, ListAlignment::Top, px(120.))
}

fn browse_row(index: usize, header: impl IntoElement, preview: Option<AnyElement>) -> AnyElement {
    div()
        .id(("quick-notes-row", index))
        .pb_2()
        .w_full()
        .flex()
        .flex_col()
        .child(header)
        .children(preview)
        .into_any_element()
}

fn stage_list_scroll(source: &ListState) -> ListState {
    let staged = browse_list(source.item_count());
    staged.scroll_to(source.logical_scroll_top());
    staged
}

fn reset_browse_list(scroll: &ListState, count: usize) {
    let mut top = scroll.logical_scroll_top();
    if top.item_ix >= count {
        top.item_ix = count.saturating_sub(1);
        top.offset_in_item = px(0.);
    }
    scroll.reset(count);
    scroll.scroll_to(top);
}

#[derive(Clone)]
pub(super) struct BrowseNoteReceipt {
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) version: u64,
    pub(super) filter: String,
    pub(super) note: Note,
}

#[derive(Clone)]
pub(super) struct BrowseNoteActionSource {
    pub(super) view: EntityId,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host_window: AnyWindowHandle,
    pub(super) host: Option<quick_notes_host::HostReceipt>,
    pub(super) host_authority: Arc<quick_notes_host::HostAuthority>,
    pub(super) source_native: NativeWindow,
    pub(super) visibility: RootVisibility,
    pub(super) visibility_revision: u64,
    pub(super) version: u64,
    pub(super) filter: String,
    pub(super) note: Note,
    pub(super) popout: bool,
    pub(super) projection_generation: Arc<AtomicU64>,
    pub(super) issued_projection_generation: u64,
}

impl BrowseNoteActionSource {
    pub(super) fn source_is_current(&self) -> bool {
        let host_current = if self.popout {
            self.host.as_ref().is_some_and(|host| {
                host.mount.matches(&self.mount)
                    && host.window == self.host_window.window_id()
                    && self.host_authority.current(host, host.window)
            })
        } else {
            self.host.is_none()
                && self.visibility.is_current(self.visibility_revision, true)
        };
        self.mount.is_current()
            && note::note_version() == self.version
            && self.projection_generation.load(Ordering::Acquire)
                == self.issued_projection_generation
            && native_window_is_valid(self.source_native)
            && current_foreground_identity() == Some(self.source_native.identity)
            && host_current
    }
}

#[derive(Clone)]
pub(super) struct NoteTemplatesQueryReveal {
    pub(super) view: EntityId,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host: quick_notes_host::HostReceipt,
    pub(super) host_authority: Arc<quick_notes_host::HostAuthority>,
    pub(super) source_native: NativeWindow,
    pub(super) source_visibility_revision: u64,
    pub(super) version: u64,
    pub(super) filter: String,
    pub(super) note: Note,
    pub(super) popout: bool,
    pub(super) projection_generation: Arc<AtomicU64>,
    pub(super) issued_projection_generation: u64,
}

impl NoteTemplatesQueryReveal {
    pub(super) fn source_is_current(&self) -> bool {
        self.mount.is_current()
            && self.host.mount.matches(&self.mount)
            && self.host_authority.current(&self.host, self.host.window)
            && native_window_is_valid(self.source_native)
            && note::note_version() == self.version
            && self.projection_generation.load(Ordering::Acquire)
                == self.issued_projection_generation
    }

    pub(super) fn is_current(
        &self,
        revision: u64,
        foreground: Option<ForegroundIdentity>,
    ) -> bool {
        self.source_visibility_revision == revision
            && foreground == Some(self.source_native.identity)
            && self.source_is_current()
    }
}

#[derive(Clone)]
enum BrowseNoteAction {
    Open,
    Edit,
    OpenExternally,
    CopyLink,
    CopySlug,
    ManageAliases,
    CreateNoteFromTemplate,
    WrapLinks,
    Remove,
    LinkTodo(TodoEntry),
}

fn browse_menu_optional_actions(
    aliases_enabled: bool,
    templates_enabled: bool,
) -> Vec<(&'static str, BrowseNoteAction)> {
    let mut actions = Vec::with_capacity(2);
    if aliases_enabled {
        actions.push(("Manage aliases", BrowseNoteAction::ManageAliases));
    }
    if templates_enabled {
        actions.push((
            "Create note from template",
            BrowseNoteAction::CreateNoteFromTemplate,
        ));
    }
    actions
}

fn browse_todo_menu_label(todo: &TodoEntry) -> String {
    format!("@todo:{} {}", todo.note_reference_id(), todo.text)
}

fn browse_todo_menu_item(
    todo: TodoEntry,
    selected: Rc<RefCell<Option<BrowseNoteAction>>>,
) -> PopupMenuItem {
    let label = browse_todo_menu_label(&todo);
    let action = BrowseNoteAction::LinkTodo(todo);
    super::note_editor::context_menu_item_wrapping(label).on_click(move |_, _, _| {
        *selected.borrow_mut() = Some(action.clone());
    })
}

fn fit_browse_context_menu(menu: PopupMenu, window: &Window) -> PopupMenu {
    // Match Kit's stock width cap while leaving its snap margin on compact hosts.
    super::note_editor::fit_context_menu(menu, window)
        .max_w(super::note_editor::context_menu_width_limit(window))
}

struct QuickNotesMenu {
    menu: Entity<PopupMenu>,
    position: Point<Pixels>,
    generation: u64,
    in_draft: bool,
    rows: popup::PopupRows,
    selection: popup::PopupSelection,
    _focus_watch: Vec<Subscription>,
    _dismiss: Subscription,
}

struct Draft {
    original: Option<Note>,
    baseline: String,
}

fn draft_blocks(pending: bool, baseline: Option<&str>, value: &str) -> bool {
    pending || baseline.is_some_and(|baseline| value != baseline)
}

fn settle_save(
    draft: &mut Option<Draft>,
    result: anyhow::Result<QuickNoteWrite>,
) -> (bool, Option<String>) {
    match result {
        Ok(QuickNoteWrite::Published(_)) => {
            *draft = None;
            (true, None)
        }
        Ok(QuickNoteWrite::Committed { cache_error, .. }) => {
            *draft = None;
            (
                false,
                Some(format!(
                    "Saved, but the notes list could not refresh: {cache_error:#}"
                )),
            )
        }
        Err(error) => (false, Some(format!("Could not save note: {error:#}"))),
    }
}

fn row_receipt_current(
    mount: &utility_mount::MountReceipt,
    current: &utility_mount::MountReceipt,
    issued_version: u64,
    current_version: u64,
    issued_filter: &str,
    current_filter: &str,
) -> bool {
    mount.is_current()
        && mount.matches(current)
        && issued_version == current_version
        && issued_filter == current_filter
}

fn open_row_receipt_current(
    mount: &utility_mount::MountReceipt,
    current: &utility_mount::MountReceipt,
    issued_version: u64,
    current_version: u64,
    issued_filter: &str,
    current_filter: &str,
    rows: &[Row],
    note: &Note,
) -> bool {
    row_receipt_current(
        mount,
        current,
        issued_version,
        current_version,
        issued_filter,
        current_filter,
    ) && rows.iter().any(|row| {
        &row.note == note
            && (issued_filter.is_empty()
                || row.search.contains(&issued_filter.to_lowercase()))
    })
}

struct GestureQuickNotesOpen {
    receipt: gesture_query::GestureQuickNotesReceipt,
    source: utility_host::ColdUtilityOrigin,
    focus_lease: Arc<AtomicBool>,
    _focus_guard: Subscription,
    owner: EntityId,
    mount: utility_mount::MountReceipt,
    fresh: bool,
}

pub(super) struct QuickNotesView {
    jump: jump::NotesJump,
    pub(super) open: bool,
    root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    native: Option<NativeWindow>,
    popout: bool,
    rehosting: bool,
    transition: u64,
    presentation_epoch: u64,
    transition_pending: bool,
    transfer_ticket: Option<quick_notes_host::TransferTicket>,
    pending_editors: Option<quick_notes_host::PreparedEditors>,
    host_receipt: Option<quick_notes_host::HostReceipt>,
    host_liveness: Option<Arc<AtomicBool>>,
    host_authority: Arc<quick_notes_host::HostAuthority>,
    activation_revision: Arc<AtomicU64>,
    lost_recovery_pending: bool,
    requested_popout_after_refresh: Option<quick_notes_host::PreferredPopoutOrigin>,
    requested_popout_focus_guard: Option<Subscription>,
    requested_focus: Option<quick_notes_host::FocusTarget>,
    visibility: RootVisibility,
    admission: Arc<RestartAdmission>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    gesture_open: Option<GestureQuickNotesOpen>,
    focus: FocusHandle,
    title_close_focus: FocusHandle,
    resize_focus: FocusHandle,
    filter: Entity<InputState>,
    body: Entity<TextareaState>,
    _subscriptions: Vec<Subscription>,
    note_settings: multi_launcher::settings::NoteSettings,
    note_owner: Arc<Mutex<Option<Arc<NotePlugin>>>>,
    reload_error: Arc<Mutex<Option<String>>>,
    notes_wake: Arc<HashWakeSignal>,
    loading: bool,
    pending: bool,
    reload_requested: bool,
    focus_guard: Option<Subscription>,
    activation_guard: Option<Subscription>,
    rows: Arc<Vec<Row>>,
    filtered: Arc<Vec<usize>>,
    version: u64,
    projection_generation: Arc<AtomicU64>,
    draft: Option<Draft>,
    context_menu: Option<QuickNotesMenu>,
    scroll: ListState,
    row_metrics: Option<(f32, f32, bool)>,
    message: Option<String>,
}

impl QuickNotesView {
    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        root: WeakEntity<RootWindow>,
        native: Option<NativeWindow>,
        host_authority: Arc<quick_notes_host::HostAuthority>,
        visibility: RootVisibility,
        admission: Arc<RestartAdmission>,
        note_settings: multi_launcher::settings::NoteSettings,
        note_owner: Arc<Mutex<Option<Arc<NotePlugin>>>>,
        reload_error: Arc<Mutex<Option<String>>>,
        notes_wake: Arc<HashWakeSignal>,
        controller: JumpModeController,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let filter = cx.new(|cx| InputState::new(window, cx));
        let body = cx.new(|cx| TextareaState::new(window, cx).context_menu(false).auto_grow(2, 6));
        let subscriptions = Self::subscribe_editors(&filter, &body, cx);
        let focus = cx.focus_handle();
        let mut view = Self {
            jump: jump::NotesJump::new(controller, &focus, window, cx),
            open: true,
            root,
            host: window.window_handle(),
            native,
            popout: false,
            rehosting: false,
            transition: 0,
            presentation_epoch: 0,
            transition_pending: false,
            transfer_ticket: None,
            pending_editors: None,
            host_receipt: None,
            host_liveness: None,
            host_authority,
            activation_revision: Arc::new(AtomicU64::new(0)),
            lost_recovery_pending: false,
            requested_popout_after_refresh: None,
            requested_popout_focus_guard: None,
            requested_focus: None,
            visibility,
            admission,
            owner,
            mount,
            gesture_open: None,
            focus,
            title_close_focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            filter,
            body,
            _subscriptions: subscriptions,
            note_settings,
            note_owner,
            reload_error,
            notes_wake,
            loading: false,
            pending: false,
            reload_requested: false,
            focus_guard: None,
            activation_guard: None,
            rows: Arc::new(Vec::new()),
            filtered: Arc::new(Vec::new()),
            version: 0,
            projection_generation: Arc::new(AtomicU64::new(1)),
            draft: None,
            context_menu: None,
            scroll: browse_list(0),
            row_metrics: None,
            message: None,
        };
        view.refresh(cx);
        view
    }

    fn subscribe_editors(
        filter: &Entity<InputState>,
        body: &Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) -> Vec<Subscription> {
        vec![
            cx.subscribe(filter, |view: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    view.reproject(cx);
                    cx.notify();
                }
            }),
            cx.subscribe(body, |view: &mut Self, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let target_slug = view.draft_target_slug(cx);
                    if let Some(slug) = target_slug {
                        let root = view.root.clone();
                        let _ = root.update(cx, |root, _| root.note_remove.revoke_if_slug(&slug));
                    }
                    cx.notify();
                }
            }),
        ]
    }

    fn focus_target(&self, window: &Window, cx: &App) -> quick_notes_host::FocusTarget {
        if self.draft.is_some() || self.body.focus_handle(cx).is_focused(window) {
            quick_notes_host::FocusTarget::DraftBody
        } else {
            quick_notes_host::FocusTarget::Filter
        }
    }

    fn preferred_popout_origin_current(
        &self,
        origin: &quick_notes_host::PreferredPopoutOrigin,
        window: &Window,
        cx: &App,
    ) -> bool {
        let target_focus = match origin.target {
            quick_notes_host::FocusTarget::Filter => self.filter.focus_handle(cx),
            quick_notes_host::FocusTarget::DraftBody => self.body.focus_handle(cx),
        };
        let Some(native) = origin.native else {
            return false;
        };
        self.open
            && !self.popout
            && !self.rehosting
            && !self.transition_pending
            && !self.loading
            && !self.pending
            && self.requested_popout_after_refresh.as_ref().is_some_and(|current| current.matches(origin))
            && origin.mount.is_current()
            && origin.mount.matches(&self.mount)
            && origin.host.window_id() == self.host.window_id()
            && origin.host.window_id() == window.window_handle().window_id()
            && origin.native == self.native
            && origin.visibility_revision == self.visibility.request_revision.load(Ordering::Acquire)
            && origin.lease.load(Ordering::Acquire)
            && !self.admission.is_fenced()
            && origin.focus.is_focused(window)
            && target_focus.contains(&origin.focus, window)
            && window.focused(cx).is_some_and(|focused| origin.focus.contains(&focused, window))
            && native_window_is_valid(native)
            && current_foreground_identity() == Some(native.identity)
            && json_utility::native_host_current(
                &self.visibility,
                origin.visibility_revision,
                Some(native),
                false,
            )
    }

    fn clear_preferred_popout_if_current(
        &mut self,
        origin: &quick_notes_host::PreferredPopoutOrigin,
    ) {
        if self.requested_popout_after_refresh.as_ref().is_some_and(|current| current.matches(origin)) {
            self.requested_popout_after_refresh = None;
            self.requested_popout_focus_guard = None;
        }
    }

    fn cancel_preferred_popout(&mut self) {
        self.requested_popout_after_refresh = None;
        self.requested_popout_focus_guard = None;
    }

    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open
            && self.mount.is_current()
            && self.popout == popout
            && self.host.window_id() == id
    }

    pub(super) fn replace_mount(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.cancel_preferred_popout();
        self.activation_revision.fetch_add(1, Ordering::AcqRel);
        let carry_gesture = self.transfer_ticket.is_some() && self.gesture_open.as_ref()
            .is_some_and(|open| open.mount.matches(&self.mount) && open.mount.is_current());
        self.mount = self.owner.attach();
        if carry_gesture && let Some(open) = self.gesture_open.as_mut() {
            open.mount = self.mount.clone();
        }
        self.host = host;
        self.native = native;
        self.focus = cx.focus_handle();
        self.jump = jump::NotesJump::new(self.jump.core.controller.fresh(), &self.focus, window, cx);
        self.title_close_focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        self.host_receipt = None;
        self.host_liveness = None;
    }

    pub(super) fn reopen_attached(
        &mut self,
        window: &mut Window,
        native: Option<NativeWindow>,
        cx: &mut Context<Self>,
    ) {
        let filter_value = self.filter.read(cx).value().to_string();
        let filter = cx.new(|cx| InputState::new(window, cx).default_value(filter_value));
        let body = cx.new(|cx| TextareaState::new(window, cx).context_menu(false).auto_grow(2, 6));
        let copied_filter = self.filter.read(cx)
            .preflight_transfer_to(&filter.read(cx))
            .and_then(|receipt| {
                self.filter.update(cx, |source, cx| {
                    filter.update(cx, |destination, cx| {
                        let transfer = source.validate_transfer_to(destination, receipt)?;
                        destination.apply_prevalidated_transfer_from(source, transfer, cx)
                    })
                })
            });
        self.open = true;
        self.draft = None;
        self.message = copied_filter.err().map(transfer_error_feedback);
        self.replace_mount(window.window_handle(), native, window, cx);
        self.set_hosted_popout(false);
        self.filter = filter;
        self.body = body;
        self._subscriptions = Self::subscribe_editors(&self.filter, &self.body, cx);
        self.reproject(cx);
        self.host_authority.clear();
        self.refresh(cx);
        cx.notify();
    }

    pub(super) fn set_hosted_popout(&mut self, value: bool) {
        self.popout = value;
    }

    pub(super) fn set_hosted_rehosting(&mut self, value: bool) {
        if self.rehosting != value {
            self.jump.invalidate();
            self.advance_open_projection_generation();
        }
        self.rehosting = value;
        if !value {
            self.transition_pending = false;
        }
    }

    pub(super) fn set_hosted_rehosting_with_gesture(&mut self, value: bool, cx: &mut Context<Self>) {
        self.set_hosted_rehosting(value);
        if !value && self.gesture_open.is_some() {
            if self.popout { self.gesture_open = None; }
            else { self.rollback_gesture_open(cx); }
        }
    }

    fn gesture_open_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open.as_ref().is_none_or(|open| gesture_owns_notes_mount(&open.mount, &self.mount)
            && root.quick_notes_view.as_ref().is_some_and(|view| view.entity_id() == open.owner)
            && open.receipt.current(root, cx))
    }

    fn gesture_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_open_current(root, cx) && self.gesture_open.as_ref().is_none_or(|open| {
            !modal && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack())
                && open.focus_lease.load(Ordering::Acquire) && open.source.host.window_id() == window.window_handle().window_id()
                && root.root_window.is_some_and(|host| host.window_id() == open.source.host.window_id())
                && root.native_window == Some(open.source.native)
                && checked_native_window(window).ok().flatten() == Some(open.source.native)
                && current_foreground_identity() == Some(open.source.native.identity)
                && json_utility::native_host_current(&root.root_visibility, open.source.revision, Some(open.source.native), false)
                && window.is_window_active() && open.source.focus.is_focused(window)
                && root.external_owner_is_current(Some(&open.source.focus), window, cx)
        })
    }

    fn rollback_gesture_open(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.gesture_open.take() else { return; };
        if !gesture_owns_notes_mount(&open.mount, &self.mount) || self.popout || self.transition_pending { return; }
        let mount = self.floating_mount_identity();
        let key = self.floating_workspace_key();
        self.open = false;
        self.jump.invalidate();
        self.owner.retire();
        self.advance_open_projection_generation();
        let root = self.root.clone();
        let owner = open.owner;
        let fresh = open.fresh;
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                if root.quick_notes_view.as_ref().is_some_and(|view| view.entity_id() == owner && !view.read(cx).open)
                    && root.floating_workspace.mounted_identity(key).is_none_or(|current| current == mount) {
                    if root.floating_workspace.is_mounted(key, mount) { root.floating_workspace.unmount(key); }
                    if fresh { root.quick_notes_view = None; }
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    fn defer_gesture_popout(&self, cx: &mut Context<Self>) {
        let Some(open) = self.gesture_open.as_ref() else { return; };
        if self.loading || self.pending || self.rehosting || self.popout { return; }
        if self.note_owner.lock().unwrap_or_else(std::sync::PoisonError::into_inner).is_none() { return; }
        let source = open.source.clone();
        let mount = open.mount.clone();
        let view = cx.entity().clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                if !gesture_owns_notes_mount(&mount, &view.read(cx).mount)
                    || view.read(cx).rehosting || view.read(cx).gesture_open.is_none() { return; }
                let current = mount.is_current() && root.quick_notes_popup.is_none()
                    && root.quick_notes_view.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
                    && source.host.update(cx, |_, window, app| {
                        let modal = window.has_active_dialog(app);
                        view.read(app).gesture_source_current(root, window, app, modal)
                    }).unwrap_or(false);
                if current {
                    view.update(cx, |view, cx| {
                        view.requested_focus = Some(if view.draft.is_some() { quick_notes_host::FocusTarget::DraftBody }
                            else { quick_notes_host::FocusTarget::Filter });
                        view.rehosting = true;
                        cx.notify();
                    });
                    root.start_hosted_rehost::<QuickNotesView>(true, None, mount.clone(), None, Some(source), cx);
                    view.update(cx, |view, cx| {
                        if mount.is_current() && mount.matches(&view.mount) && !view.popout && !view.rehosting {
                            view.rollback_gesture_open(cx);
                        }
                    });
                } else {
                    view.update(cx, |view, cx| view.rollback_gesture_open(cx));
                }
            });
        }).detach();
    }

    pub(super) fn popout(&self) -> bool {
        self.popout
    }

    pub(super) fn rehosting(&self) -> bool {
        self.rehosting
    }

    pub(super) fn host_receipt(&self) -> Option<quick_notes_host::HostReceipt> {
        self.host_receipt.clone()
    }

    pub(super) fn host_liveness(&self) -> Option<Arc<AtomicBool>> {
        self.host_liveness.clone()
    }

    pub(super) fn host_is_fenced(&self) -> bool {
        self.admission.is_fenced()
    }

    pub(super) fn mount_receipt(&self) -> utility_mount::MountReceipt {
        self.mount.clone()
    }

    pub(super) fn root_handle(&self) -> WeakEntity<RootWindow> {
        self.root.clone()
    }

    pub(super) fn native_window(&self) -> Option<NativeWindow> {
        self.native
    }

    pub(super) fn native_host_current(&self, window: WindowId) -> bool {
        self.popout
            && self.host.window_id() == window
            && self.host_receipt.as_ref().is_some_and(|receipt| {
                receipt.window == window && self.host_authority.current(receipt, window)
            })
    }

    pub(super) fn transfer_source_current(
        &self,
        root: &RootWindow,
        window: &Window,
        cx: &App,
        modal: bool,
    ) -> bool {
        if !self.gesture_source_current(root, window, cx, modal) { return false; }
        let Some(ticket) = self.transfer_ticket.as_ref() else {
            return false;
        };
        if !self.open
            || !self.rehosting
            || !self.transition_pending
            || self.admission.is_fenced()
            || modal
            || ticket.transition != self.transition
            || ticket.presentation != self.presentation_epoch
        {
            return false;
        }
        let source_still_attached = ticket.source.is_current()
            && self.mount.matches(&ticket.source)
            && self.host.window_id() == ticket.source_window
            && (ticket.source_popout
                || window.window_handle().window_id() == ticket.source_window);
        let staged_destination = self.pending_editors.as_ref().is_some_and(|prepared| {
            prepared.source.matches(&ticket.source)
                && prepared.destination.is_current()
                && prepared.destination.matches(&self.mount)
                && prepared.destination_window.window_id() == self.host.window_id()
        });
        if !source_still_attached && !staged_destination {
            return false;
        }

        if ticket.source_popout {
            ticket.source_host.as_ref().is_some_and(|receipt| {
                match ticket.source_native {
                    Some(native) => {
                        root.quick_notes_native_host_is_current(
                            receipt,
                            ticket.source_window,
                            Some(native),
                        ) && current_foreground_identity() == Some(native.identity)
                    }
                    None => {
                        !cfg!(windows)
                            && root.quick_notes_host_authority.current(receipt, ticket.source_window)
                    }
                }
            })
        } else {
            root.root_window.is_some_and(|host| host.window_id() == ticket.source_window)
                && root.native_window == ticket.source_native
                && ticket.source_native.is_some_and(|native| {
                    native_window_is_valid(native)
                        && current_foreground_identity() == Some(native.identity)
                        && json_utility::native_host_current(
                            &self.visibility,
                            ticket.source_visibility_revision,
                            Some(native),
                            false,
                        )
                })
                && window.window_handle().window_id() == ticket.source_window
                && window.is_window_active()
        }
    }

    pub(super) fn transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        if !self.gesture_open_current(root, cx) { return false; }
        let Some(ticket) = self.transfer_ticket.as_ref() else {
            return false;
        };
        let Some(prepared) = self.pending_editors.as_ref() else {
            return false;
        };
        if !self.open
            || !self.rehosting
            || !self.transition_pending
            || self.admission.is_fenced()
            || ticket.transition != self.transition
            || !prepared.destination.is_current()
            || !prepared.destination.matches(&self.mount)
            || prepared.destination_window.window_id() != self.host.window_id()
            || !prepared.target_popout
        {
            return false;
        }
        let Some(native) = self.native else {
            return !cfg!(windows) && prepared.target_popout;
        };
        let Some(popup) = root.quick_notes_popup.as_ref() else { return false; };
        popup.window.window_id() == self.host.window_id()
            && popup.native == Some(native)
            && native_window_is_valid(native)
            && current_foreground_identity() == Some(native.identity)
    }

    pub(super) fn dock_destination_current(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
    ) -> bool {
        self.open
            && self.rehosting
            && self.transition_pending
            && !self.popout
            && self.mount.is_current()
            && receipt.matches(&self.mount)
            && self.host.window_id() == window
            && self.pending_editors.as_ref().is_some_and(|prepared| {
                prepared.destination.is_current()
                    && prepared.destination.matches(receipt)
                    && prepared.destination_window.window_id() == window
                    && !prepared.target_popout
            })
    }

    pub(super) fn begin_editor_transfer(
        &mut self,
        source: &utility_mount::MountReceipt,
    ) -> Result<Option<u64>, String> {
        if !self.open
            || !self.rehosting
            || self.transition_pending
            || self.loading
            || self.pending
            || !source.is_current()
            || !source.matches(&self.mount)
            || self.admission.is_fenced()
        {
            return Err("Finish the current Quick Notes refresh or save before changing windows.".into());
        }
        let source_window = self.host.window_id();
        let source_native = self.native;
        let source_host = if self.popout {
            let Some(receipt) = self.host_receipt.as_ref() else {
                return Err("Quick Notes' native host receipt is unavailable.".into());
            };
            if !self.host_authority.current(receipt, source_window) {
                return Err("Quick Notes' native host changed before its transfer began.".into());
            }
            Some(receipt.clone())
        } else {
            None
        };
        self.transition = self.transition.wrapping_add(1).max(1);
        self.advance_open_projection_generation();
        self.transition_pending = true;
        self.pending_editors = None;
        let focus = self.requested_focus.take().unwrap_or_else(|| {
            if self.draft.is_some() {
                quick_notes_host::FocusTarget::DraftBody
            } else {
                quick_notes_host::FocusTarget::Filter
            }
        });
        self.transfer_ticket = Some(quick_notes_host::TransferTicket {
            transition: self.transition,
            presentation: self.presentation_epoch,
            source: source.clone(),
            source_window,
            source_popout: self.popout,
            source_native,
            source_host,
            source_visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
            recovering_lost_host: false,
            focus,
        });
        Ok(Some(self.transition))
    }

    pub(super) fn begin_lost_host_recovery(
        &mut self,
        source: &utility_mount::MountReceipt,
        cx: &mut Context<Self>,
    ) -> Result<u64, String> {
        if !self.open
            || !self.popout
            || self.rehosting
            || self.transition_pending
            || self.loading
            || self.pending
            || !source.is_current()
            || !source.matches(&self.mount)
            || self.admission.is_fenced()
        {
            return Err("Quick Notes cannot recover while its current work is unsettled.".into());
        }
        let source_host = self.host_receipt.clone()
            .ok_or_else(|| "Quick Notes lost-host receipt is unavailable.".to_owned())?;
        if source_host.window != self.host.window_id()
            || self.host_liveness.as_ref().is_none_or(|live| live.load(Ordering::Acquire))
        {
            return Err("Quick Notes lost-host receipt is no longer exact.".into());
        }
        self.transition = self.transition.wrapping_add(1).max(1);
        self.advance_open_projection_generation();
        self.transition_pending = true;
        self.rehosting = true;
        self.lost_recovery_pending = true;
        self.pending_editors = None;
        self.filter.update(cx, |filter, cx| filter.set_readonly(true, cx));
        self.body.update(cx, |body, cx| body.set_readonly(true, cx));
        self.transfer_ticket = Some(quick_notes_host::TransferTicket {
            transition: self.transition,
            presentation: self.presentation_epoch,
            source: source.clone(),
            source_window: self.host.window_id(),
            source_popout: true,
            source_native: self.native,
            source_host: Some(source_host),
            source_visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
            recovering_lost_host: true,
            focus: self.requested_focus.unwrap_or_else(|| {
                if self.draft.is_some() {
                    quick_notes_host::FocusTarget::DraftBody
                } else {
                    quick_notes_host::FocusTarget::Filter
                }
            }),
        });
        Ok(self.transition)
    }

    pub(super) fn mark_lost_host_pending(
        &mut self,
        receipt: &quick_notes_host::HostReceipt,
    ) -> Option<utility_mount::MountReceipt> {
        if !self.open
            || !self.popout
            || !self.host_receipt.as_ref().is_some_and(|current| current.matches(receipt))
            || self.host_liveness.as_ref().is_none_or(|live| live.load(Ordering::Acquire))
        {
            return None;
        }
        self.lost_recovery_pending = true;
        Some(self.mount.clone())
    }

    pub(super) fn lost_recovery_attempt_current(
        &self,
        receipt: &quick_notes_host::HostReceipt,
    ) -> bool {
        self.open
            && self.lost_recovery_pending
            && self.rehosting
            && self.transition_pending
            && self.transfer_ticket.as_ref().is_some_and(|ticket| {
                ticket.recovering_lost_host
                    && ticket.source_host.as_ref().is_some_and(|source| source.matches(receipt))
            })
            && !self.admission.is_fenced()
    }

    pub(super) fn lost_recovery_ticket_id(
        &self,
        receipt: &quick_notes_host::HostReceipt,
    ) -> Option<u64> {
        self.lost_recovery_attempt_current(receipt)
            .then(|| self.transfer_ticket.as_ref().map(|ticket| ticket.transition))
            .flatten()
    }

    pub(super) fn lost_host_still_current(
        &self,
        receipt: &quick_notes_host::HostReceipt,
    ) -> bool {
        self.open
            && self.lost_recovery_pending
            && (self.host_receipt.as_ref().is_some_and(|current| current.matches(receipt))
                || self.transfer_ticket.as_ref().is_some_and(|ticket| {
                    ticket.recovering_lost_host
                        && ticket.source_host.as_ref().is_some_and(|source| source.matches(receipt))
                }))
    }

    pub(super) fn lost_host_recovery_ready(
        &self,
        receipt: &quick_notes_host::HostReceipt,
        admission_open: bool,
    ) -> bool {
        if self.lost_recovery_attempt_current(receipt) {
            return !self.loading && !self.pending && admission_open;
        }
        quick_notes_host::lost_host_recovery_ready(
            self.open,
            self.popout,
            self.transition_pending || self.rehosting,
            self.loading,
            self.pending,
            admission_open,
            self.lost_host_still_current(receipt),
        )
    }

    pub(super) fn prepare_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        target_popout: bool,
        transfer_state: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let ticket = ticket.ok_or_else(|| "Quick Notes transfer ticket is missing.".to_owned())?;
        let active = self.transfer_ticket.as_ref().ok_or_else(|| "Quick Notes transfer was superseded.".to_owned())?;
        if !self.transition_pending
            || !self.rehosting
            || active.transition != ticket
            || active.presentation != self.presentation_epoch
            || !active.source.matches(source)
            || !destination.is_current()
            || !destination.matches(&self.mount)
            || self.host.window_id() != window.window_handle().window_id()
            || self.popout != target_popout
        {
            return Err("Quick Notes changed while its destination editors were being prepared.".into());
        }
        let filter_text = self.filter.read(cx).value().to_string();
        let body_text = self.body.read(cx).value().to_string();
        let filter = cx.new(|cx| InputState::new(window, cx).default_value(filter_text));
        let body = cx.new(|cx| {
            TextareaState::new(window, cx)
                .context_menu(false)
                .default_value(body_text)
                .auto_grow(2, 6)
        });
        let filter_receipt = if transfer_state {
            Some(
                self.filter
                    .read(cx)
                    .preflight_transfer_to(&filter.read(cx))
                    .map_err(transfer_error_feedback)?,
            )
        } else {
            None
        };
        let body_receipt = if transfer_state {
            Some(
                self.body
                    .read(cx)
                    .preflight_transfer_to(&body.read(cx))
                    .map_err(transfer_error_feedback)?,
            )
        } else {
            None
        };
        let scroll = stage_list_scroll(&self.scroll);
        filter.update(cx, |filter, cx| filter.set_readonly(true, cx));
        body.update(cx, |body, cx| body.set_readonly(true, cx));
        let subscriptions = Self::subscribe_editors(&filter, &body, cx);
        self.pending_editors = Some(quick_notes_host::PreparedEditors {
            transition: ticket,
            source: source.clone(),
            destination: destination.clone(),
            destination_window: window.window_handle(),
            target_popout,
            filter,
            filter_receipt,
            body,
            body_receipt,
            scroll,
            transfer_state,
            subscriptions,
        });
        Ok(())
    }

    pub(super) fn commit_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        target_popout: bool,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let ticket_id = ticket.ok_or_else(|| "Quick Notes transfer ticket is missing.".to_owned())?;
        let transfer_state = {
            let active = self.transfer_ticket.as_ref()
                .ok_or_else(|| "Quick Notes transfer was superseded.".to_owned())?;
            let prepared = self.pending_editors.as_ref()
                .ok_or_else(|| "Quick Notes destination editors were not prepared.".to_owned())?;
            if !self.transition_pending
                || active.transition != ticket_id
                || active.presentation != self.presentation_epoch
                || !quick_notes_host::prepared_destination_matches(
                    active,
                    prepared.transition,
                    &prepared.source,
                    &prepared.destination,
                    prepared.destination_window.window_id(),
                    prepared.target_popout,
                    ticket_id,
                    source,
                    destination,
                    window.window_handle().window_id(),
                    target_popout,
                )
                || !self.open
                || self.admission.is_fenced()
                || self.pending
                || self.loading
                || self.host.window_id() != window.window_handle().window_id()
                || cfg!(windows) && target_popout && native.is_none()
                || native.is_some_and(|native| {
                    !native_window_is_valid(native)
                        || !active.recovering_lost_host
                            && current_foreground_identity() != Some(native.identity)
                })
            {
                return Err("Quick Notes transition was superseded before the checked host switch.".into());
            }
            prepared.transfer_state
        };
        if transfer_state {
            let (destination_filter, destination_body, filter_receipt, body_receipt) = {
                let prepared = self.pending_editors.as_mut()
                    .ok_or_else(|| "Quick Notes destination editors were retired before validation.".to_owned())?;
                (
                    prepared.filter.clone(),
                    prepared.body.clone(),
                    prepared.filter_receipt.take()
                        .ok_or_else(|| "Quick Notes filter receipt is missing.".to_owned())?,
                    prepared.body_receipt.take()
                        .ok_or_else(|| "Quick Notes body receipt is missing.".to_owned())?,
                )
            };
            let filter_transfer = self.filter.read(cx)
                .validate_transfer_to(&destination_filter.read(cx), filter_receipt)
                .map_err(transfer_error_feedback)?;
            let body_transfer = self.body.read(cx)
                .validate_transfer_to(&destination_body.read(cx), body_receipt)
                .map_err(transfer_error_feedback)?;
            let source = self.filter.clone();
            source.update(cx, |source, cx| destination_filter.update(cx, |destination, cx| {
                destination.apply_prevalidated_transfer_from(source, filter_transfer, cx)
            })).map_err(transfer_error_feedback)?;
            let source = self.body.clone();
            source.update(cx, |source, cx| destination_body.update(cx, |destination, cx| {
                destination.apply_prevalidated_transfer_from(source, body_transfer, cx)
            })).map_err(transfer_error_feedback)?;
        } else if self.pending_editors.as_ref().is_some_and(|prepared| {
            prepared.filter_receipt.is_some() || prepared.body_receipt.is_some()
        }) {
            return Err("Quick Notes destination contains mismatched editor receipts.".into());
        }

        if let Some(prepared) = self.pending_editors.as_ref() {
            prepared.filter.update(cx, |filter, cx| filter.set_readonly(false, cx));
            prepared.body.update(cx, |body, cx| body.set_readonly(false, cx));
        }
        let focus = self.transfer_ticket.as_ref()
            .map(|active| active.focus)
            .ok_or_else(|| "Quick Notes transfer was superseded before commit.".to_owned())?;

        let prepared = self.pending_editors.take()
            .ok_or_else(|| "Quick Notes destination editors were retired before commit.".to_owned())?;
        self.filter = prepared.filter;
        self.body = prepared.body;
        self.scroll = prepared.scroll;
        self._subscriptions = prepared.subscriptions;
        self.host = window.window_handle();
        self.native = native;
        self.popout = target_popout;
        self.presentation_epoch = self.presentation_epoch.wrapping_add(1).max(1);
        self.host_receipt = target_popout.then(|| quick_notes_host::HostReceipt {
            mount: destination.clone(),
            transition: ticket_id,
            presentation: self.presentation_epoch,
            window: window.window_handle().window_id(),
        });
        self.host_liveness = target_popout.then(|| Arc::new(AtomicBool::new(true)));
        self.requested_focus = Some(focus);
        self.transfer_ticket = None;
        self.transition_pending = false;
        self.lost_recovery_pending = false;
        self.rehosting = false;
        self.gesture_open = None;
        self.reproject(cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn restore_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        restored: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let ticket_id = ticket.ok_or_else(|| "Quick Notes rollback ticket is missing.".to_owned())?;
        let active = self.transfer_ticket.as_ref().ok_or_else(|| "Quick Notes rollback was superseded.".to_owned())?;
        if !quick_notes_host::transfer_source_matches(
            active,
            ticket_id,
            self.presentation_epoch,
            source,
            window.window_handle().window_id(),
            self.popout,
        )
            || !restored.is_current()
            || !restored.matches(&self.mount)
        {
            return Err("Quick Notes rollback no longer owns its exact original window.".into());
        }
        // This is the original live Window. Keep its source entities intact so
        // IME composition, undo history and selection survive the rollback.
        let focus = active.focus;
        let was_popout = active.source_popout;
        self.pending_editors = None;
        self.host = window.window_handle();
        self.popout = was_popout;
        self.presentation_epoch = self.presentation_epoch.wrapping_add(1).max(1);
        self.host_receipt = was_popout.then(|| quick_notes_host::HostReceipt {
            mount: restored.clone(),
            transition: ticket_id,
            presentation: self.presentation_epoch,
            window: window.window_handle().window_id(),
        });
        self.host_liveness = was_popout.then(|| Arc::new(AtomicBool::new(true)));
        self.requested_focus = Some(focus);
        self.transfer_ticket = None;
        self.transition_pending = false;
        self.rehosting = false;
        cx.notify();
        Ok(())
    }

    pub(super) fn cancel_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
    ) {
        if self.transfer_ticket.as_ref().is_some_and(|active| {
            Some(active.transition) == ticket && active.source.matches(source)
        }) {
            self.transfer_ticket = None;
            self.pending_editors = None;
            self.transition_pending = false;
            self.rehosting = false;
        }
    }

    pub(super) fn recover_lost_source_editor_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        restored: &utility_mount::MountReceipt,
        source_host_lost: bool,
        source_native: Option<NativeWindow>,
        destination_native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        let ticket_id = ticket.ok_or_else(|| "Quick Notes recovery ticket is missing.".to_owned())?;
        let active = self.transfer_ticket.as_mut()
            .ok_or_else(|| "Quick Notes recovery was superseded.".to_owned())?;
        if active.transition != ticket_id
            || !active.source.matches(source)
            || !active.source_popout
            || !source_host_lost
            || active.source_native != source_native
            || active.source_host.as_ref().is_none_or(|receipt| {
                receipt.window != active.source_window
                    || !receipt.mount.matches(source)
            })
            || source_native.is_some_and(native_window_is_valid)
            || !restored.is_current()
            || !restored.matches(&self.mount)
            || self.popout
            || self.host.window_id() != window.window_handle().window_id()
            || self.native != destination_native
        {
            return Err("Quick Notes lost-host recovery no longer owns its exact source and attached destination.".into());
        }
        active.recovering_lost_host = true;
        if self.pending_editors.as_ref().is_none_or(|prepared| {
            prepared.destination_window.window_id() != window.window_handle().window_id()
                || !prepared.destination.matches(restored)
                || prepared.target_popout
        }) {
            self.pending_editors = None;
            if let Err(error) = self.prepare_editor_transfer(
                ticket, source, restored, false, true, window, cx,
            ) {
                self.prepare_editor_transfer(ticket, source, restored, false, false, window, cx)
                    .map_err(|fallback| format!("Could not recover Quick Notes editors ({error}); {fallback}"))?;
                self.message = Some(format!("Quick Notes was recovered, but native editing history or caret state could not be transferred: {error}"));
            }
        }
        self.commit_editor_transfer(ticket, source, restored, false, destination_native, window, cx)?;
        Ok(true)
    }

    pub(super) fn transfer_requires_activation(&self) -> bool {
        true
    }

    pub(super) fn focus_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_mounted_in(window.window_handle().window_id(), self.popout) {
            return;
        }
        self.focus_transition_target(self.requested_focus.unwrap_or_else(|| {
            if self.draft.is_some() { quick_notes_host::FocusTarget::DraftBody } else { quick_notes_host::FocusTarget::Filter }
        }), window, cx);
    }

    pub(super) fn focus_transition_target(
        &mut self,
        target: quick_notes_host::FocusTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let target_id = window.window_handle().window_id();
        let (filter, body, prepared_target) = self.pending_editors.as_ref().map_or(
            (self.filter.clone(), self.body.clone(), None),
            |prepared| (prepared.filter.clone(), prepared.body.clone(), Some(prepared.destination_window.window_id())),
        );
        if prepared_target.is_some_and(|id| id != target_id)
            || prepared_target.is_none() && self.host.window_id() != target_id
        {
            return false;
        }
        match target {
            quick_notes_host::FocusTarget::Filter => filter.focus_handle(cx).focus(window, cx),
            quick_notes_host::FocusTarget::DraftBody => body.focus_handle(cx).focus(window, cx),
        }
        true
    }

    pub(super) fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        let target_window = window.window_handle().window_id();
        let (filter, body, prepared_target) = self.pending_editors.as_ref().map_or(
            (self.filter.clone(), self.body.clone(), None),
            |prepared| (prepared.filter.clone(), prepared.body.clone(), Some(prepared.destination_window.window_id())),
        );
        let entity_host_matches = prepared_target.map_or(self.host.window_id() == target_window, |id| id == target_window);
        entity_host_matches
            && (filter.focus_handle(cx).is_focused(window)
                || body.focus_handle(cx).is_focused(window)
                || self.owns_floating_focus(window, cx))
    }

    pub(super) fn set_host_error(&mut self, message: Option<String>) {
        if let Some(message) = message {
            self.message = Some(match self.message.as_deref() {
                Some(detail) if detail.contains("editing history or caret state could not be transferred") => {
                    format!("{message} {detail}")
                }
                _ => message,
            });
        }
    }

    pub(super) fn set_host_geometry_error(&mut self, message: Option<String>) {
        if let Some(message) = message {
            self.message = Some(message);
        }
    }

    pub(super) fn report_host_message(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.message = Some(message.into());
        cx.notify();
    }

    pub(super) fn report_lost_recovery_message(&mut self, cx: &mut Context<Self>) {
        if self.message.is_none() {
            self.message = Some("Quick Notes was recovered into the launcher after its native window closed.".into());
            cx.notify();
        }
    }

    pub(super) fn shutdown_host(&mut self, cx: &mut Context<Self>) {
        self.jump.invalidate();
        self.cancel_preferred_popout();
        self.activation_revision.fetch_add(1, Ordering::AcqRel);
        if let Some(receipt) = self.host_receipt.take() {
            self.host_authority.retire(&receipt);
        }
        if let Some(liveness) = self.host_liveness.take() {
            liveness.store(false, Ordering::Release);
        }
        self.open = false;
        self.rehosting = false;
        self.transition_pending = false;
        self.lost_recovery_pending = false;
        self.transfer_ticket = None;
        self.pending_editors = None;
        self.owner.retire();
        self.draft = None;
        cx.notify();
    }

    fn request_rehost(&mut self, target_popout: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx)
            || self.pending
            || self.loading
            || self.rehosting
            || self.transition_pending
            || self.popout == target_popout
        {
            return;
        }
        self.cancel_preferred_popout();
        self.activation_revision.fetch_add(1, Ordering::AcqRel);
        self.requested_focus = Some(self.focus_target(window, cx));
        self.queue_rehost(target_popout, self.requested_focus.unwrap_or(quick_notes_host::FocusTarget::Filter), cx);
    }

    pub(super) fn request_preferred_popout(
        &mut self,
        window: &mut Window,
        query: String,
        cx: &mut Context<Self>,
    ) {
        if self.rehosting || self.popout || self.pending || self.admission.is_fenced() {
            return;
        }
        let target = if self.draft.is_some() {
            quick_notes_host::FocusTarget::DraftBody
        } else {
            quick_notes_host::FocusTarget::Filter
        };
        let focus = match target {
            quick_notes_host::FocusTarget::Filter => self.filter.focus_handle(cx),
            quick_notes_host::FocusTarget::DraftBody => self.body.focus_handle(cx),
        };
        if !focus.is_focused(window) {
            return;
        }
        let owner_ready = self.note_owner.lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_some();
        if self.loading || !owner_ready {
            self.cancel_preferred_popout();
            let lease = Arc::new(AtomicBool::new(true));
            let focus_lease = lease.clone();
            let focus_guard = cx.on_focus_out(&focus, window, move |_, _, _, _| {
                focus_lease.store(false, Ordering::Release);
            });
            self.requested_popout_after_refresh = Some(quick_notes_host::PreferredPopoutOrigin {
                mount: self.mount.clone(),
                host: self.host.clone(),
                native: self.native,
                visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
                query,
                focus,
                target,
                lease,
            });
            self.requested_popout_focus_guard = Some(focus_guard);
            return;
        }
        self.queue_rehost(true, target, cx);
    }

    fn defer_preferred_popout(
        &self,
        origin: quick_notes_host::PreferredPopoutOrigin,
        cx: &mut Context<Self>,
    ) {
        let host = origin.host.clone();
        let root = self.root.clone();
        let weak = cx.entity().downgrade();
        let view_id = cx.entity_id();
        cx.spawn(async move |_, cx| {
            let _ = host.update(cx, |_, window, cx| {
                let root = root.clone();
                let weak = weak.clone();
                let origin = origin.clone();
                window.defer(cx, move |window, app| {
                    let root_current = root.update(app, |root, cx| {
                        let Some(native) = origin.native else { return false; };
                        root.quick_notes_view.as_ref().is_some_and(|view| view.entity_id() == view_id)
                            && root.root_window.is_some_and(|root_window| {
                                root_window.window_id() == origin.host.window_id()
                                    && window.window_handle().window_id() == origin.host.window_id()
                            })
                            && root.native_window == Some(native)
                            && root.root_visibility.request_revision.load(Ordering::Acquire)
                                == origin.visibility_revision
                            && root.query.read(cx).value().as_str() == origin.query.as_str()
                            && !root.restart_admission.is_fenced()
                            && window.is_window_active()
                            && !window.has_active_dialog(cx)
                            && native_window_is_valid(native)
                            && current_foreground_identity() == Some(native.identity)
                            && json_utility::native_host_current(
                                &root.root_visibility,
                                origin.visibility_revision,
                                Some(native),
                                false,
                            )
                            && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                    }).unwrap_or(false);
                    if !root_current {
                        let _ = weak.update(app, |view, _| {
                            view.clear_preferred_popout_if_current(&origin);
                        });
                        return;
                    }
                    let _ = weak.update(app, |view, cx| {
                        if view.preferred_popout_origin_current(&origin, window, cx) {
                            view.clear_preferred_popout_if_current(&origin);
                            view.queue_rehost(true, origin.target, cx);
                        } else {
                            view.clear_preferred_popout_if_current(&origin);
                        }
                    });
                });
            });
        }).detach();
    }

    fn queue_rehost(
        &mut self,
        target_popout: bool,
        focus: quick_notes_host::FocusTarget,
        cx: &mut Context<Self>,
    ) {
        self.cancel_preferred_popout();
        self.requested_focus = Some(focus);
        self.advance_open_projection_generation();
        self.rehosting = true;
        let source = self.mount.clone();
        let gesture = self.native.map(|native| hash_dock::Gesture {
            source: native,
            foreground_authorized: native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity),
            visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
        });
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| root.start_quick_notes_rehost(target_popout, gesture, source, cx));
        }).detach();
        cx.notify();
    }

    pub(super) fn request_popout_button(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        browse_height: Option<Pixels>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        Button::new("quick-notes-popout")
            .label("Pop Out")
            .small()
            .when_some(browse_height, |button, height| button.h(height))
            .disabled(self.rehosting || self.pending || self.loading)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.floating_workspace_key() == key && view.floating_mount_is_current(mount) {
                    view.request_rehost(true, window, cx);
                }
            }))
            .into_any_element()
    }
    pub(super) fn blocks_close(&self, cx: &App) -> bool {
        self.rehosting
            || self.transition_pending
            || self.lost_recovery_pending
            || draft_blocks(
            self.pending,
            self.draft.as_ref().map(|draft| draft.baseline.as_str()),
            self.body.read(cx).value().as_str(),
        )
    }
    pub(super) fn lost_recovery_pending(&self) -> bool {
        self.lost_recovery_pending
    }
    pub(super) fn floating_workspace_key(&self) -> floating_workspace::FloatingWindowKey {
        floating_workspace_key(&self.mount)
    }
    pub(super) fn floating_mount_identity(&self) -> floating_workspace::MountIdentity {
        floating_mount_identity(&self.mount)
    }
    pub(super) fn floating_mount_is_current(
        &self,
        mount: floating_workspace::MountIdentity,
    ) -> bool {
        self.open
            && !self.popout
            && self.mount.is_current()
            && self.floating_mount_identity() == mount
            && (!self.rehosting
                || self.transition_pending
                    && self.pending_editors.as_ref().is_some_and(|prepared| {
                        prepared.destination.is_current()
                            && prepared.destination.matches(&self.mount)
                            && prepared.destination_window.window_id() == self.host.window_id()
                    }))
    }
    pub(super) fn resize_focus_handle(&self) -> FocusHandle {
        self.resize_focus.clone()
    }
    pub(super) fn resize_handle_is_focused(&self, window: &Window) -> bool {
        self.resize_focus.is_focused(window)
    }
    pub(super) fn owns_floating_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
            || self.title_close_focus.is_focused(window)
            || self.resize_focus.is_focused(window)
    }
    pub(super) fn focus_content(&self, window: &mut Window, cx: &mut Context<Self>) {
        let (filter, body, pending_window) = self.pending_editors.as_ref().map_or(
            (self.filter.clone(), self.body.clone(), None),
            |prepared| (prepared.filter.clone(), prepared.body.clone(), Some(prepared.destination_window.window_id())),
        );
        if pending_window.is_some_and(|id| id != window.window_handle().window_id()) {
            return;
        }
        if self.draft.is_some() {
            body.focus_handle(cx).focus(window, cx);
        } else {
            filter.focus_handle(cx).focus(window, cx);
        }
    }
    fn floating_close_button(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        Button::new("quick-notes-window-close")
            .label("×")
            .accessibility_label("Close Quick Notes")
            .tooltip("Close (Ctrl+W)")
            .small()
            .ghost()
            .w(px(28.0))
            .px_0()
            .text_size(px(18.0))
            .track_focus(&self.title_close_focus)
            .tab_index(0)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.floating_workspace_key() == key && view.floating_mount_is_current(mount) {
                    view.close(window, cx);
                }
            }))
            .into_any_element()
    }
    fn native_dock_button(&mut self, browse_height: Option<Pixels>, cx: &mut Context<Self>) -> AnyElement {
        Button::new("quick-notes-native-dock")
            .label("Dock")
            .small()
            .when_some(browse_height, |button, height| button.h(height))
            .disabled(self.rehosting || self.pending || self.loading)
            .on_click(cx.listener(|view, _, window, cx| {
                view.request_rehost(false, window, cx);
            }))
            .into_any_element()
    }
    pub(super) fn focus_resize_handle(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.resize_focus.focus(window, cx);
    }
    pub(super) fn ensure_floating_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_floating_focus(window, cx) {
            self.focus_content(window, cx);
        }
    }
    fn draft_target_slug(&self, cx: &App) -> Option<String> {
        let draft = self.draft.as_ref()?;
        if let Some(original) = &draft.original {
            return Some(original.slug.clone());
        }
        let body = self.body.read(cx).value().to_string();
        let title = body.lines().next()?;
        let slug = multi_launcher::common::slug::slugify(title);
        (!slug.is_empty()).then_some(slug)
    }
    pub(super) fn owns_removal_slug(&self, slug: &str, cx: &App) -> bool {
        self.open
            && self.mount.is_current()
            && self.draft_target_slug(cx).as_deref() == Some(slug)
    }
    fn reproject(&mut self, cx: &App) {
        self.jump.invalidate();
        let filter = self.filter.read(cx).value().to_lowercase();
        self.filtered = Arc::new(
            self.rows
                .iter()
                .enumerate()
                .filter_map(|(index, row)| {
                    (filter.is_empty() || row.search.contains(&filter)).then_some(index)
                })
                .collect(),
        );
        reset_browse_list(&self.scroll, self.filtered.len());
        self.advance_open_projection_generation();
    }

    fn advance_open_projection_generation(&self) {
        self.projection_generation.fetch_add(1, Ordering::AcqRel);
    }

    fn browse_action_source(
        &self,
        view: EntityId,
        receipt: &BrowseNoteReceipt,
        cx: &App,
    ) -> Option<BrowseNoteActionSource> {
        let source = BrowseNoteActionSource {
            view,
            mount: receipt.mount.clone(),
            host_window: self.host,
            host: self.host_receipt.clone(),
            host_authority: Arc::clone(&self.host_authority),
            source_native: self.native?,
            visibility: self.visibility.clone(),
            visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
            version: receipt.version,
            filter: receipt.filter.clone(),
            note: receipt.note.clone(),
            popout: self.popout,
            projection_generation: Arc::clone(&self.projection_generation),
            issued_projection_generation: self.projection_generation.load(Ordering::Acquire),
        };
        self.browse_action_source_is_current(&source, cx).then_some(source)
    }

    pub(super) fn browse_action_source_is_current(
        &self,
        source: &BrowseNoteActionSource,
        cx: &App,
    ) -> bool {
        self.open
            && self.popout == source.popout
            && self.host.window_id() == source.host_window.window_id()
            && self.native == Some(source.source_native)
            && self.mount.matches(&source.mount)
            && match (self.host_receipt.as_ref(), source.host.as_ref()) {
                (Some(current), Some(issued)) => current.matches(issued),
                (None, None) => true,
                _ => false,
            }
            && Arc::ptr_eq(&self.host_authority, &source.host_authority)
            && Arc::ptr_eq(&self.projection_generation, &source.projection_generation)
            && self.projection_generation.load(Ordering::Acquire)
                == source.issued_projection_generation
            && source.source_is_current()
            && self.open_receipt_current(
                &source.mount,
                source.version,
                &source.filter,
                &source.note,
                cx,
            )
    }

    pub(super) fn open_receipt_current(
        &self,
        mount: &utility_mount::MountReceipt,
        version: u64,
        filter: &str,
        note: &Note,
        cx: &App,
    ) -> bool {
        self.open
            && self.draft.is_none()
            && !self.pending
            && open_row_receipt_current(
                mount,
                &self.mount,
                version,
                self.version,
                filter,
                self.filter.read(cx).value().as_str(),
                &self.rows,
                note,
            )
    }

    pub(super) fn note_templates_query_source_is_current(
        &self,
        source: &NoteTemplatesQueryReveal,
        cx: &App,
    ) -> bool {
        self.popout == source.popout
            && self.native == Some(source.source_native)
            && self.mount.matches(&source.mount)
            && self.host_receipt.as_ref().is_some_and(|host| host.matches(&source.host))
            && Arc::ptr_eq(&self.host_authority, &source.host_authority)
            && self.host_authority.current(&source.host, source.host.window)
            && Arc::ptr_eq(&self.projection_generation, &source.projection_generation)
            && self.projection_generation.load(Ordering::Acquire)
                == source.issued_projection_generation
            && source.source_is_current()
            && self.open_receipt_current(
                &source.mount,
                source.version,
                &source.filter,
                &source.note,
                cx,
            )
    }

    pub(super) fn begin_native_note_open_receipt(
        &mut self,
        note: Note,
        version: u64,
        filter: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(quick_notes_host::NativeNoteOpenReceipt, Subscription)> {
        if !self.popout
            || self.loading
            || self.pending
            || self.rehosting
            || self.transition_pending
            || self.lost_recovery_pending
            || self.draft.is_some()
            || !self.open_receipt_current(&self.mount, version, &filter, &note, cx)
            || !self.current(window, cx)
        {
            return None;
        }
        let host = self.host_receipt.clone()?;
        let native = self.native?;
        let focus = window.focused(cx)?;
        if host.window != window.window_handle().window_id()
            || !host.mount.matches(&self.mount)
            || !self.host_authority.current(&host, host.window)
            || !native_window_is_valid(native)
            || current_foreground_identity() != Some(native.identity)
        {
            return None;
        }
        let focus_lease = Arc::new(AtomicBool::new(true));
        let leased = focus_lease.clone();
        let focus_guard = cx.on_focus_out(&focus, window, move |_, _, _, _| {
            leased.store(false, Ordering::Release);
        });
        Some((
            quick_notes_host::NativeNoteOpenReceipt {
                view: cx.entity_id(),
                mount: self.mount.clone(),
                host,
                window: self.host.clone(),
                native,
                focus,
                focus_lease,
                projection_generation: self.projection_generation.clone(),
                issued_projection_generation: self.projection_generation.load(Ordering::Acquire),
                open_attempt: 0,
                note,
                version,
                filter,
            },
            focus_guard,
        ))
    }

    pub(super) fn native_note_open_current(
        &self,
        receipt: &quick_notes_host::NativeNoteOpenReceipt,
        window: Option<&Window>,
        cx: &App,
        require_focus: bool,
        require_foreground: bool,
    ) -> bool {
        self.open
            && self.popout
            && !self.loading
            && !self.pending
            && !self.rehosting
            && !self.transition_pending
            && !self.lost_recovery_pending
            && self.draft.is_none()
            && receipt.mount.is_current()
            && receipt.mount.matches(&self.mount)
            && receipt.host.mount.matches(&receipt.mount)
            && receipt.host.window == receipt.window.window_id()
            && self.host.window_id() == receipt.window.window_id()
            && self.native == Some(receipt.native)
            && self.host_receipt.as_ref().is_some_and(|host| host.matches(&receipt.host))
            && self.host_authority.current(&receipt.host, receipt.host.window)
            && native_window_is_valid(receipt.native)
            && note::note_version() == receipt.version
            && self.open_receipt_current(
                &receipt.mount,
                receipt.version,
                &receipt.filter,
                &receipt.note,
                cx,
            )
            && receipt.projection_generation.load(Ordering::Acquire)
                == receipt.issued_projection_generation
            && ((!require_focus && !require_foreground)
                || receipt.focus_lease.load(Ordering::Acquire))
            && (!require_focus
                || window.is_some_and(|window| {
                        window.window_handle().window_id() == receipt.window.window_id()
                            && window.is_window_active()
                            && receipt.focus.is_focused(window)
                            && window.focused(cx).is_some_and(|focus| {
                                receipt.focus.contains(&focus, window)
                            })
                    }))
            && (!require_foreground
                || current_foreground_identity() == Some(receipt.native.identity))
    }

    fn handle_close_shortcut(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if close_shortcut(&event.keystroke.key, event.keystroke.modifiers)
            && self.owns_floating_focus(window, cx)
        {
            window.prevent_default();
            cx.stop_propagation();
            if !event.is_held && self.context_menu.is_none() {
                self.close(window, cx);
            }
        }
    }

    pub(super) fn handle_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        if self.context_menu.is_some() || !self.open || !self.owns_floating_focus(window, cx) || !self.current(window, cx) {
            return false;
        }
        if !held && !self.pending {
            if self.draft.is_some() {
                if self.blocks_close(cx) {
                    self.message = Some(WAIT.into());
                    cx.notify();
                    return true;
                }
                self.draft = None;
                self.message = None;
                self.settle_deferred_reload(cx);
                self.filter.focus_handle(cx).focus(window, cx);
            } else {
                self.close(window, cx);
            }
            cx.notify();
        }
        true
    }
    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) {
            return;
        }
        if self.blocks_close(cx) {
            self.message = Some(WAIT.into());
            cx.notify();
            return;
        }
        self.cancel_preferred_popout();
        let owns = self.owns_floating_focus(window, cx);
        let focus = window.focused(cx).unwrap_or_else(|| self.focus.clone());
        let root = self.root.clone();
        let entity = cx.entity_id();
        let native = self.native;
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        if self.popout {
            self.shutdown_host(cx);
            window.remove_window();
            return;
        }
        self.open = false;
        self.jump.invalidate();
        self.advance_open_projection_generation();
        self.owner.retire();
        self.draft = None;
        if owns {
            window.defer(cx, move |window, app| {
                let _ =
                    root.update(app, |root, cx| {
                        let valid =
                            root.quick_notes_view.as_ref().is_some_and(|view| {
                                view.entity_id() == entity && !view.read(cx).open
                            }) && root.root_window.is_some_and(|host| {
                                host.window_id() == window.window_handle().window_id()
                            }) && native.is_some_and(|native| {
                                root.native_window == Some(native)
                                    && current_foreground_identity() == Some(native.identity)
                                    && json_utility::native_host_current(
                                        &root.root_visibility,
                                        revision,
                                        Some(native),
                                        false,
                                    )
                            }) && window.is_window_active()
                                && !window.has_active_dialog(cx)
                                && root.action_sheet.is_none()
                                && root.context_favorite_popup.is_none()
                                && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                                && window
                                    .focused(cx)
                                    .is_none_or(|current| focus.contains(&current, window));
                        if valid {
                            root.query.focus_handle(cx).focus(window, cx);
                        }
                        cx.notify();
                    });
            });
        }
        cx.notify();
    }
    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.current_with_popup(window, cx, false)
    }

    fn current_with_popup(&self, window: &mut Window, cx: &mut Context<Self>, popup: bool) -> bool {
        let window_id = window.window_handle().window_id();
        let common = self.open
            && self.mount.is_current()
            && !self.admission.is_fenced()
            && !self.rehosting
            && !self.transition_pending
            && self.host.window_id() == window_id
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && self.native.is_some_and(|native| native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity));
        if !common || popup && !self.popup_owns_focus(window, cx) {
            return false;
        }
        if self.popout {
            self.host_receipt.as_ref().is_some_and(|receipt| {
                self.host_authority.current(receipt, window_id)
            })
        } else {
            self.native.is_some_and(|native| json_utility::native_host_current(
                &self.visibility,
                self.visibility.request_revision.load(Ordering::Acquire),
                Some(native),
                false,
            )) && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                if popup {
                    !root.root_menu_or_dialog_open(&window.context_stack())
                } else {
                    root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                }
            })
        }
    }
    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        if !self.open {
            return;
        }
        if self.loading || self.draft.is_some() {
            self.reload_requested = true;
            return;
        }
        if self
            .note_owner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .is_none()
        {
            self.message = Some("Loading notes…".into());
            cx.notify();
            return;
        }
        self.loading = true;
        self.advance_open_projection_generation();
        let mount = self.mount.clone();
        let task_lists_enabled = self.note_settings.task_lists_enabled;
        let task = cx.background_executor().spawn(async move {
            note::quick_note_browse_snapshot().map(|(version, notes)| {
                let rows = notes.into_iter().map(|(note, backlinks)| {
                    let checkboxes = if task_lists_enabled {
                        note.content.lines().filter(|line| note::is_quick_note_checkbox_line(line)).count()
                    } else {
                        0
                    };
                    Row {
                        search: note::quick_note_search_text(&note),
                        preview: note::quick_note_preview(&note.content),
                        backlinks,
                        checkboxes,
                        note,
                    }
                }).collect::<Vec<_>>();
                (version, rows)
            })
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                view.loading = false;
                if !mount.is_current() || !mount.matches(&view.mount) || !view.open {
                    if view.open {
                        view.refresh(cx);
                    }
                    return;
                }
                if view.draft.is_some() {
                    view.reload_requested = true;
                    return;
                }
                match result {
                    Ok((version, rows)) => {
                        view.version = version;
                        view.rows = Arc::new(rows);
                        view.reproject(cx);
                        view.message = view
                            .reload_error
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner)
                            .as_ref()
                            .map(|error| format!("Could not refresh notes: {error}"));
                    }
                    Err(error) => view.message = Some(format!("Could not load notes: {error:#}")),
                }
                if std::mem::take(&mut view.reload_requested) {
                    view.refresh(cx);
                } else if view.gesture_open.is_some() {
                    view.defer_gesture_popout(cx);
                } else if let Some(origin) = view.requested_popout_after_refresh.clone() {
                    view.defer_preferred_popout(origin, cx);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn settle_deferred_reload(&mut self, cx: &mut Context<Self>) {
        if std::mem::take(&mut self.reload_requested) {
            self.refresh(cx);
        }
    }
    fn begin_edit(&mut self, original: Option<Note>, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.draft.is_some() || !self.current(window, cx) {
            return;
        }
        if let Some(slug) = original.as_ref().map(|note| note.slug.clone()) {
            let root = self.root.clone();
            let _ = root.update(cx, |root, _| root.note_remove.revoke_if_slug(&slug));
        }
        let baseline = original
            .as_ref()
            .map_or_else(String::new, |note| note.content.clone());
        self.body.update(cx, |body, cx| {
            let end = baseline.len();
            body.set_value(baseline.clone(), window, cx);
            body.set_selected_range_with_direction(end..end, false, cx);
        });
        self.draft = Some(Draft { original, baseline });
        self.jump.invalidate();
        self.advance_open_projection_generation();
        self.body.focus_handle(cx).focus(window, cx);
        cx.notify();
    }
    pub(super) fn browse_removal_source_is_current(
        &self,
        receipt: &BrowseNoteReceipt,
        window: &Window,
        cx: &App,
    ) -> bool {
        self.host.window_id() == window.window_handle().window_id()
            && !self.rehosting
            && !self.transition_pending
            && self.open_receipt_current(&receipt.mount, receipt.version, &receipt.filter, &receipt.note, cx)
    }

    fn activate_browse_note(
        &mut self,
        receipt: BrowseNoteReceipt,
        action: BrowseNoteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.browse_removal_source_is_current(&receipt, window, cx)
            || !self.current(window, cx)
        {
            return;
        }
        if matches!(action, BrowseNoteAction::ManageAliases) && !self.note_settings.aliases_enabled {
            return;
        }
        if matches!(action, BrowseNoteAction::CreateNoteFromTemplate) {
            if self.note_settings.templates_enabled {
                self.open_note_templates_query(receipt, window, cx);
            }
            return;
        }
        if matches!(action, BrowseNoteAction::Remove) {
            let root = self.root.clone();
            let view = cx.weak_entity();
            let generation = self.projection_generation.clone();
            let expected_generation = generation.load(Ordering::Acquire);
            let native = self.native;
            let popout = self.popout;
            window.defer(cx, move |window, app| {
                let _ = root.update(app, |root, cx| {
                    root.start_browse_note_remove(
                        view, receipt, generation, expected_generation, native, popout, window, cx,
                    );
                });
            });
            return;
        }
        match action {
            BrowseNoteAction::Edit => {
                self.begin_edit(Some(receipt.note), window, cx);
                return;
            }
            BrowseNoteAction::Open | BrowseNoteAction::ManageAliases => {}
            _ => {
                self.run_browse_note_effect(receipt, action, window, cx);
                return;
            }
        }
        let BrowseNoteReceipt { mount, version, filter, note } = receipt;
        let root = self.root.clone();
        if self.popout {
            let Some((source, focus_guard)) =
                self.begin_native_note_open_receipt(note, version, filter, window, cx)
            else {
                return;
            };
            window.defer(cx, move |window, app| {
                let _ = root.update(app, |root, cx| {
                    root.open_checked_native_quick_note(source, focus_guard, window, cx);
                });
            });
        } else {
            window.defer(cx, move |window, app| {
                let _ = root.update(app, |root, cx| {
                    root.open_checked_note(
                        note,
                        version,
                        super::note_editor::OpenOrigin::Quick { mount, version, filter },
                        window,
                        cx,
                    );
                });
            });
        }
    }

    fn open_note_templates_query(
        &mut self,
        receipt: BrowseNoteReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(native), Some(host)) = (self.native, self.host_receipt.clone()) else {
            return;
        };
        let source = NoteTemplatesQueryReveal {
            view: cx.entity_id(),
            mount: receipt.mount,
            host,
            host_authority: Arc::clone(&self.host_authority),
            source_native: native,
            source_visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
            version: receipt.version,
            filter: receipt.filter,
            note: receipt.note,
            popout: self.popout,
            projection_generation: Arc::clone(&self.projection_generation),
            issued_projection_generation: self.projection_generation.load(Ordering::Acquire),
        };
        if self.popout {
            if !self.visibility.request_quick_notes_template_query(source) {
                self.message = Some("The Quick Notes host changed before Note Templates could open.".into());
                cx.notify();
            }
            return;
        }

        let result = self.root.update(cx, |root, cx| {
            root.apply_quick_notes_template_query(
                &source,
                source.source_visibility_revision,
                window,
                cx,
            )
        });
        match result {
            Ok(true) => {}
            Ok(false) => {
                self.message = Some("The Quick Notes host changed before Note Templates could open.".into());
                cx.notify();
            }
            Err(error) => {
                self.message = Some(format!("Could not open Note Templates: {error}"));
                cx.notify();
            }
        }
    }

    fn run_browse_note_effect(
        &mut self,
        receipt: BrowseNoteReceipt,
        action: BrowseNoteAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let note = receipt.note.clone();
        let version = receipt.version;
        let wrap_source = matches!(action, BrowseNoteAction::WrapLinks)
            .then(|| self.browse_action_source(cx.entity_id(), &receipt, cx))
            .flatten();
        if matches!(action, BrowseNoteAction::WrapLinks) && wrap_source.is_none() {
            return;
        }
        let (Some(root), Some(native), Some(permit)) =
            (self.root.upgrade(), self.native, self.admission.admit())
        else {
            return;
        };
        let text = match &action {
            BrowseNoteAction::CopyLink => Some(format!("[[{}]]", note.slug)),
            BrowseNoteAction::CopySlug => Some(note.slug.clone()),
            BrowseNoteAction::OpenExternally | BrowseNoteAction::WrapLinks | BrowseNoteAction::LinkTodo(_) => None,
            BrowseNoteAction::Open | BrowseNoteAction::Edit | BrowseNoteAction::ManageAliases
                | BrowseNoteAction::CreateNoteFromTemplate | BrowseNoteAction::Remove => return,
        };
        let wrap_links = matches!(action, BrowseNoteAction::WrapLinks);
        if wrap_links {
            if let Some(editor) = root.read(cx).note_editors.live_editor_for_note(&note, cx) {
                let source = wrap_source.expect("WrapLinks source was checked above");
                let Some(destination) = editor
                    .read(cx)
                    .quick_notes_wrap_destination(editor.entity_id())
                else {
                    self.message = Some("The Note Editor is changing windows or saving. Try again when it is ready.".into());
                    cx.notify();
                    return;
                };
                let destination_host = editor.read(cx).host_window();
                let owner = cx.weak_entity();
                let root = root.downgrade();
                let same_window = destination_host.window_id() == window.window_handle().window_id();
                window.defer(cx, move |source_window, app| {
                    let source_current = root.update(app, |root, cx| {
                        root.quick_notes_browse_action_source_is_current(
                            &source,
                            Some(&mut *source_window),
                            cx,
                        )
                    }).unwrap_or(false);
                    if !source_current {
                        return;
                    }
                    let wrapped = if same_window {
                        root.update(app, |root, cx| {
                            root.wrap_quick_notes_editor_links(
                                editor.clone(),
                                source.clone(),
                                destination.clone(),
                                source_window,
                                cx,
                            )
                        }).unwrap_or(false)
                    } else {
                        destination_host.update(app, |_, destination_window, app| {
                            root.update(app, |root, cx| {
                                root.wrap_quick_notes_editor_links(
                                    editor.clone(),
                                    source.clone(),
                                    destination.clone(),
                                    destination_window,
                                    cx,
                                )
                            }).unwrap_or(false)
                        }).unwrap_or(false)
                    };
                    if !wrapped {
                        let _ = owner.update(app, |view, cx| {
                            if view.browse_action_source_is_current(&source, cx) {
                                view.message = Some("The Note Editor changed before its live draft could be wrapped.".into());
                            }
                            cx.notify();
                        });
                    }
                });
                return;
            }
            if root.read(cx).note_editors.owned_removal_slugs(cx).contains(&note.slug) {
                self.message = Some("Another Note Editor owns this slug.".into());
                cx.notify();
                return;
            }
        }
        let writes_note = wrap_links || matches!(action, BrowseNoteAction::LinkTodo(_));
        let reservations = root.read(cx).note_editors.save_reservation_registry();
        let notes_wake = self.notes_wake.clone();
        let clipboard = text.is_some();
        let lease = Arc::new(AtomicBool::new(true));
        let admitted = root.update(cx, |root, cx| {
            if clipboard && (root.clipboard_modify_startup.pending
                || root.clipboard_modify_view.as_ref().is_some_and(|view| view.read(cx).blocks_close()))
            {
                return false;
            }
            if !root.external_launch.begin_auxiliary_effect(lease.clone(), clipboard) {
                return false;
            }
            if clipboard && let Some(modify) = &root.clipboard_modify_view {
                modify.update(cx, |view, cx| {
                    view.retire_read_for_effect();
                    cx.notify();
                });
            }
            true
        });
        if !admitted {
            self.message = Some("Another external action is still active.".into());
            cx.notify();
            return;
        }
        let projection = self.projection_generation.clone();
        let generation = projection.load(Ordering::Acquire);
        let mount = self.mount.clone();
        let visibility = self.visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let popout = self.popout;
        let worker_lease = lease.clone();
        let admission = self.admission.clone();
        let focus = window.focused(cx);
        let blur_lease = lease.clone();
        let blur = focus.map(|focus| cx.on_blur(&focus, window, move |_, _, _| {
            blur_lease.store(false, Ordering::Release);
        }));
        let activation_lease = lease.clone();
        let activation = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                activation_lease.store(false, Ordering::Release);
            }
        });
        let task = cx.background_executor().spawn(async move {
            let current = || {
                worker_lease.load(Ordering::Acquire) && !admission.is_fenced()
                    && projection.load(Ordering::Acquire) == generation && mount.is_current()
                    && json_utility::native_host_current(&visibility, revision, Some(native), popout)
                    && current_foreground_identity() == Some(native.identity)
            };
            if let Some(text) = text {
                return super::external_launch::copy_if_current(
                    &multi_launcher::clipboard_modify::ArboardClipboardBackend,
                    &text,
                    &current,
                ).map(|()| None);
            }
            if writes_note {
                let (content, message) = match action {
                    BrowseNoteAction::WrapLinks => {
                        let report = multi_launcher::notes_markdown::links::wrap_plain_urls(&note.content);
                        if report.wrapped == 0 {
                            return Ok(Some("No unwrapped links found.".to_owned()));
                        }
                        (report.content, format!("Wrapped {} links.", report.wrapped))
                    }
                    BrowseNoteAction::LinkTodo(todo) => {
                        if !current() || !load_todos_or_last_good(TODO_FILE).contains(&todo) {
                            return Err("The selected todo changed. Choose it again.".to_owned());
                        }
                        (format!("{}\n@todo:{}", note.content, todo.note_reference_id()),
                            "Linked todo.".to_owned())
                    }
                    _ => unreachable!("only Browse note writes enter this branch"),
                };
                let result = note::write_quick_note_if(
                    QuickNoteDraft::Editor { original: &note, content: &content },
                    || current() && note::note_version() == version
                        && !super::note_editor::reservation_blocks_note(&reservations, &note.slug, &note.path),
                ).map_err(|error| error.to_string())?;
                notes_wake.notify();
                return match result {
                    QuickNoteWrite::Published(_) => Ok(Some(message)),
                    QuickNoteWrite::Committed { cache_error, .. } => Err(format!(
                        "The note was written, but Notes could not refresh its cache: {cache_error:#}"
                    )),
                };
            }
            multi_launcher::actions::exec::checked_local_file(&note.path).map_err(|error| error.to_string())?;
            multi_launcher::actions::exec::launch_association_if_current(note.path.as_os_str(), current)
                .map(|()| None).map_err(|error| error.to_string())
        });
        cx.spawn(async move |view, cx| {
            let _permit = permit;
            let _guards = (blur, activation);
            let result = task.await;
            let _ = root.update(cx, |root, _| root.external_launch.finish_auxiliary_effect(&lease));
            let _ = view.update(cx, |view, cx| {
                if view.projection_generation.load(Ordering::Acquire) == generation {
                    match result {
                        Ok(Some(message)) => {
                            view.message = Some(message);
                            if writes_note {
                                view.refresh(cx);
                            }
                        }
                        Err(error) => view.message = Some(format!("Quick Notes action failed: {error}")),
                        Ok(None) => return,
                    }
                    cx.notify();
                }
            });
        }).detach();
    }

    fn open_templates(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.note_settings.templates_enabled || self.draft.is_some() || !self.current(window, cx) {
            return;
        }
        let Some(native) = self.native else { return; };
        let focus = self.filter.focus_handle(cx);
        let mount = self.mount.clone();
        let popout = self.popout;
        let _ = self.root.update(cx, |root, cx| {
            root.open_note_templates(native, focus, Some(mount), popout, window, cx);
        });
    }

    fn open_unused_assets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.draft.is_some() || !self.current(window, cx) {
            return;
        }
        let Some(native) = self.native else { return; };
        let focus = self.filter.focus_handle(cx);
        let receipt = self.mount.clone();
        let popout = self.popout;
        let _ = self.root.update(cx, |root, cx| {
            root.open_unused_note_assets(native, focus, Some(receipt), popout, window, cx);
        });
    }

    fn open_browse_menu(
        &mut self,
        receipt: BrowseNoteReceipt,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.context_menu.is_some()
            || !self.browse_removal_source_is_current(&receipt, window, cx)
            || !self.current(window, cx)
        {
            return false;
        }
        let generation = self.projection_generation.load(Ordering::Acquire);
        let return_focus = window.focused(cx).filter(|focus| self.focus.contains(focus, window))
            .unwrap_or_else(|| self.filter.focus_handle(cx));
        let selected = Rc::new(RefCell::new(None));
        let rows = popup::PopupRows::browse(
            self.note_settings.aliases_enabled,
            self.note_settings.templates_enabled,
            load_todos_or_last_good(TODO_FILE).into_iter().take(8),
            cx,
        );
        let selection = popup::PopupSelection::Browse(selected.clone());
        // The entity owns focus and dismissal. The retained rows own navigation
        // so Jump can measure each item, including the Meta submenu.
        let menu = PopupMenu::build(window, cx, |menu, _, _| menu);
        let focus_watch = popup::watch_focus(&menu, &rows, window, cx);
        let owner = cx.weak_entity();
        let popup_focus = menu.focus_handle(cx);
        let popup_controls = rows.focus_handles();
        let dismiss = window.subscribe(&menu, cx, move |dismissed, _: &DismissEvent, window, app| {
            let _ = owner.update(app, |view, cx| {
                if !view.context_menu.as_ref().is_some_and(|open| open.menu == dismissed) {
                    return;
                }
                view.context_menu = None;
                view.jump.invalidate();
                cx.notify();
                let action = selected.borrow_mut().take();
                let owner = cx.weak_entity();
                let receipt = receipt.clone();
                let return_focus = return_focus.clone();
                let popup_focus = popup_focus.clone();
                let popup_controls = popup_controls.clone();
                window.defer(cx, move |window, app| {
                    let _ = owner.update(app, |view, cx| {
                        if view.context_menu.is_some()
                            || view.projection_generation.load(Ordering::Acquire) != generation
                            || !view.browse_removal_source_is_current(&receipt, window, cx)
                            || !window.is_window_active()
                            || window.focused(cx).is_some_and(|current| {
                                current != return_focus && current != popup_focus
                                    && !popup_controls.contains(&current)
                            })
                        {
                            return;
                        }
                        return_focus.focus(window, cx);
                        if let Some(action) = action {
                            view.activate_browse_note(receipt, action, window, cx);
                        }
                    });
                });
            });
        });
        self.jump.invalidate();
        self.context_menu = Some(QuickNotesMenu {
            position,
            menu: menu.clone(),
            generation,
            in_draft: false,
            rows,
            selection,
            _focus_watch: focus_watch,
            _dismiss: dismiss,
        });
        menu.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    fn open_draft_menu(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.draft.is_none() || self.pending || self.rehosting
            || self.context_menu.is_some() || !self.current(window, cx)
        {
            return false;
        }
        let body = self.body.clone();
        let input = body.read(cx);
        let source = input.value();
        let selection = input.selected_range();
        let caret = if input.is_selection_reversed() { selection.start } else { selection.end };
        let generation = self.projection_generation.load(Ordering::Acquire);
        let selected = Rc::new(RefCell::new(false));
        let return_focus = body.focus_handle(cx);
        let rows = popup::PopupRows::draft(cx);
        let selection = popup::PopupSelection::Draft(selected.clone());
        let menu = PopupMenu::build(window, cx, |menu, _, _| menu);
        let focus_watch = popup::watch_focus(&menu, &rows, window, cx);
        let owner = cx.weak_entity();
        let focus = menu.focus_handle(cx);
        let popup_controls = rows.focus_handles();
        let dismiss = window.subscribe(&menu, cx, move |dismissed, _: &DismissEvent, window, app| {
            let _ = owner.update(app, |view, cx| {
                if !view.context_menu.as_ref().is_some_and(|open| open.menu == dismissed) {
                    return;
                }
                view.context_menu = None;
                view.jump.invalidate();
                cx.notify();
                let selected = selected.replace(false);
                let body = body.clone();
                let source = source.clone();
                let return_focus = return_focus.clone();
                let focus = focus.clone();
                let popup_controls = popup_controls.clone();
                let owner = cx.weak_entity();
                window.defer(cx, move |window, app| {
                    let _ = owner.update(app, |view, cx| {
                        if view.draft.is_none() || view.pending || view.rehosting
                            || view.context_menu.is_some()
                            || view.projection_generation.load(Ordering::Acquire) != generation
                            || view.body != body || !window.is_window_active()
                            || window.focused(cx).is_some_and(|current| {
                                current != return_focus && current != focus
                                    && !popup_controls.contains(&current)
                            })
                        {
                            return;
                        }
                        return_focus.focus(window, cx);
                        if !selected || !view.current(window, cx) {
                            return;
                        }
                        body.update(cx, |input, cx| {
                            if input.value() != source || !source.is_char_boundary(caret)
                                || input.marked_text_range(window, cx).is_some()
                            {
                                return;
                            }
                            input.set_selected_range_with_direction(caret..caret, false, cx);
                            input.replace(note::format_note_timestamp(chrono::Local::now()), window, cx);
                        });
                    });
                });
            });
        });
        self.jump.invalidate();
        self.context_menu = Some(QuickNotesMenu { position, menu: menu.clone(), generation, in_draft: true, rows, selection, _focus_watch: focus_watch, _dismiss: dismiss });
        menu.focus_handle(cx).focus(window, cx);
        cx.notify();
        true
    }

    #[inline(never)]
    fn draft_textarea(&self, body: &Entity<TextareaState>, cx: &Context<Self>) -> AnyElement {
        div().id("quick-notes-draft-text").flex().flex_1().min_h(px(0.0))
            .child(Textarea::new(body).flex_1().min_h(px(0.0)).aria_label("Note text"))
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                let modifiers = event.keystroke.modifiers;
                if !event.is_held && event.keystroke.key == "f10" && modifiers.shift
                    && !modifiers.control && !modifiers.alt && !modifiers.platform
                    && view.body.focus_handle(cx).is_focused(window)
                {
                    let position = view.body.read(cx).input_bounds().origin;
                    if view.open_draft_menu(position, window, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|view, event: &MouseDownEvent, window, cx| {
                if view.open_draft_menu(event.position, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .into_any_element()
    }

    #[inline(never)]
    fn render_context_menu(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let open = self.context_menu.as_ref()?;
        if open.in_draft != self.draft.is_some() || self.pending || self.rehosting
            || open.generation != self.projection_generation.load(Ordering::Acquire)
        {
            self.context_menu = None;
            self.jump.invalidate();
            return None;
        }
        let position = open.position;
        Some(deferred(anchored().position(position).snap_to_window_with_margin(px(8.0))
            .anchor(Anchor::TopLeft).child(self.render_jump_popup(window, cx)))
            .with_priority(gpui_kit::base::POPUP_PRIORITY).into_any_element())
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || !self.current(window, cx) {
            return;
        }
        let Some(draft) = &self.draft else {
            return;
        };
        let original = draft.original.clone();
        let content = self.body.read(cx).value().to_string();
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.body.focus_handle(cx).focus(window, cx);
        self.pending = true;
        self.advance_open_projection_generation();
        self.body.update(cx, |body, cx| body.set_readonly(true, cx));
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        self.focus_guard = Some(cx.on_focus_out(&self.focus, window, move |_, _, _, _| {
            blur.store(false, Ordering::Release)
        }));
        let active = lease.clone();
        self.activation_guard = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                active.store(false, Ordering::Release);
            }
        }));
        let mount = self.mount.clone();
        let admission = self.admission.clone();
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        let visibility = self.visibility.clone();
        let native = self.native;
        let host_window = self.host.window_id();
        let source_popout = self.popout;
        let source_host_receipt = self.host_receipt.clone();
        let host_authority = self.host_authority.clone();
        let task = cx.background_executor().spawn(async move {
            let draft = match original.as_ref() {
                Some(original) => QuickNoteDraft::Edit {
                    original,
                    content: &content,
                },
                None => QuickNoteDraft::New(&content),
            };
            let current_host = || {
                if source_popout {
                    source_host_receipt.as_ref().is_some_and(|receipt| {
                        receipt.window == host_window
                            && receipt.mount.matches(&mount)
                            && host_authority.current(receipt, host_window)
                            && native.is_some_and(|native| {
                                native_window_is_valid(native)
                                    && current_foreground_identity() == Some(native.identity)
                            })
                    })
                } else {
                    native.is_some_and(|native| {
                        json_utility::native_host_current(&visibility, revision, Some(native), false)
                            && current_foreground_identity() == Some(native.identity)
                    })
                }
            };
            let result = note::write_quick_note_if(draft, || {
                mount.is_current()
                    && !admission.is_fenced()
                    && current_host()
                    && lease.load(Ordering::Acquire)
            });
            (permit, result)
        });
        let receipt = self.mount.clone();
        let host = self.host;
        cx.spawn(async move |weak, cx| {
            let (permit, result) = task.await;
            let committed = weak
                .update(cx, |view, cx| {
                    if !receipt.is_current() || !receipt.matches(&view.mount) {
                        return false;
                    }
                    view.pending = false;
                    view.focus_guard = None;
                    view.activation_guard = None;
                    view.body
                        .update(cx, |body, cx| body.set_readonly(false, cx));
                    let (refresh, message) = settle_save(&mut view.draft, result);
                    view.message = message;
                    if refresh {
                        view.notes_wake.notify();
                        view.refresh(cx);
                    }
                    cx.notify();
                    view.draft.is_none()
                })
                .unwrap_or(false);
            if committed {
                let _ = host.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if receipt.is_current()
                            && receipt.matches(&view.mount)
                            && view.draft.is_none()
                            && view.body.focus_handle(cx).is_focused(window)
                            && view.current(window, cx)
                        {
                            view.filter.focus_handle(cx).focus(window, cx);
                        }
                    });
                });
            }
            drop(permit);
        })
        .detach();
        cx.notify();
    }
}

pub(super) fn attached_frame(
    root: WeakEntity<RootWindow>,
    view: Entity<QuickNotesView>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
) -> AnyElement {
    AttachedFrame { root, view, key, mount, palette, metrics }.into_any_element()
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<QuickNotesView>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
}

impl RenderOnce for AttachedFrame {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root.clone()
            .update(app, |root, cx| self.frame(root, window, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl AttachedFrame {
    #[inline(never)]
    fn frame(
        self,
        root: &mut RootWindow,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) -> Option<AnyElement> {
        let Self { ref view, ref key, ref mount, palette, metrics, .. } = self;
        if !root.floating_workspace_mount_is_current(*key, *mount, cx) {
            return None;
        }
        let fitted = root.floating_workspace.fit_client_window(
            *key,
            FLOATING_DEFAULT_SIZE,
            None,
        )?;
        let title_capture = root.floating_workspace.reserve_capture(
            *key,
            *mount,
            floating_workspace::PointerKind::Move,
        )?;
        let resize_capture = root.floating_workspace.reserve_capture(
            *key,
            *mount,
            floating_workspace::PointerKind::Resize,
        )?;
        Some(floating_frame(
            view.clone(),
            *key,
            *mount,
            fitted,
            root.root_scroll.bounds().origin,
            title_capture,
            resize_capture,
            palette,
            metrics,
            root.floating_workspace.focused_window() == Some(*key),
            window,
            cx,
        ))
    }
}

fn floating_frame(
    view: Entity<QuickNotesView>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    workspace_origin: gpui::Point<gpui::Pixels>,
    title_capture: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    selected: bool,
    window: &Window,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let resize_focus = view.read(cx).resize_focus_handle();
    let title_payload = super::FloatingWorkspacePointerPayload {
        capture: title_capture,
        resize: None,
        geometry: fitted,
    };
    let title_mouse_down = title_payload.clone();
    let title_drag = title_payload;
    let resize_payload = super::FloatingWorkspacePointerPayload {
        capture: resize_capture,
        resize: None,
        geometry: fitted,
    };
    let resize_mouse_down = resize_payload.clone();
    let resize_drag = resize_payload;
    let close_button = view.update(cx, |view, cx| view.floating_close_button(key, mount, cx));
    let close_owner = view.downgrade();
    let focused = view.read(cx).owns_floating_focus(window, cx);
    let title_bar = div()
        .id("quick-notes-floating-titlebar")
        .role(Role::Group)
        .aria_label("Quick Notes title bar")
        .flex()
        .flex_shrink_0()
        .items_center()
        .w_full()
        .h(px(42.0))
        .px(px(metrics.panel_padding))
        .bg(appearance::to_hsla(if selected {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(
            div()
                .id("quick-notes-floating-drag-region")
                .role(Role::Group)
                .aria_label("Quick Notes title bar drag region")
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                        root.begin_floating_workspace_pointer_capture(
                            &title_mouse_down,
                            event.position,
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .on_drag(title_drag, |_, _, _, cx| cx.new(|_| Empty))
                .child(Label::new("Quick Notes").text_size(px(metrics.heading_text_size))),
        )
        .child(close_button);
    let resize_handle = div()
        .id("quick-notes-floating-resize-handle")
        .absolute()
        .right_0()
        .bottom_0()
        .size(px(26.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Quick Notes window")
        .key_context("QuickNotesWindow")
        .track_focus(&resize_focus)
        .tab_index(0)
        .bg(appearance::to_hsla(palette.window_surface))
        .text_color(appearance::to_hsla(palette.accent))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                root.begin_floating_workspace_pointer_capture(
                    &resize_mouse_down,
                    event.position,
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        .on_drag(resize_drag, |_, _, _, cx| cx.new(|_| Empty))
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    key,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }))
        .child(Label::new("↘").text_size(px(metrics.heading_text_size)));
    floating_workspace::floating_frame(
        SharedString::from("quick-notes-floating-frame"),
        "Quick Notes floating window",
        fitted.relative_to(workspace_origin),
        appearance::to_hsla(palette.window_surface),
        appearance::to_hsla(if focused {
            palette.focus
        } else {
            palette.control_border
        }),
        metrics.corner_radius,
        title_bar,
        div()
            .id("quick-notes-floating-content")
            .relative()
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .overflow_hidden()
            .child(view.clone())
            .child(resize_handle),
    )
    .key_context("QuickNotesWindow")
    .capture_key_down(move |event: &KeyDownEvent, window, app| {
        if close_shortcut(&event.keystroke.key, event.keystroke.modifiers) {
            let _ = close_owner.update(app, |view, cx| {
                if view.floating_mount_is_current(mount) {
                    view.handle_close_shortcut(event, window, cx);
                }
            });
        }
    })
    .on_drop(cx.listener(|root, paths: &ExternalPaths, window, cx| {
        root.receive_external_drop(paths.0.iter().cloned().collect(), window, cx)
    }))
    .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
        root.capture_root_pointer_down(cx);
    }))
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(move |root, _, window, cx| {
            root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
        }),
    )
    .on_drag_move(cx.listener(
        move |root, event: &DragMoveEvent<super::FloatingWorkspacePointerPayload>, _, cx| {
            let payload = event.drag(cx).clone();
            root.update_floating_workspace_pointer_drag(
                key,
                &payload,
                event.event.position,
                cx,
            );
        },
    ))
    .into_any_element()
}

impl Drop for QuickNotesView {
    fn drop(&mut self) {
        self.owner.retire();
    }
}

impl Render for QuickNotesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (draft, publisher) = self.begin_jump(cx);
        let staged = self.pending_editors.as_ref().filter(|prepared| {
            self.rehosting
                && self.transition_pending
                && prepared.destination.is_current()
                && prepared.destination.matches(&self.mount)
                && prepared.destination_window.window_id() == window.window_handle().window_id()
                && prepared.destination_window.window_id() == self.host.window_id()
        });
        let filter = staged.map_or_else(|| self.filter.clone(), |prepared| prepared.filter.clone());
        let body = staged.map_or_else(|| self.body.clone(), |prepared| prepared.body.clone());
        let list_scroll = staged.map_or_else(|| self.scroll.clone(), |prepared| prepared.scroll.clone());
        let controls_enabled = !self.rehosting;
        let browse_metrics = appearance::current(cx).metrics;
        let mut panel = div()
            .id("quick-notes-pane")
            .key_context("QuickNotesPane")
            .track_focus(&self.focus)
            .when(self.popout, |panel| panel.capture_key_down(cx.listener(Self::handle_close_shortcut)))
            .capture_action(
                cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                    if view.context_menu.is_none() && view.owns_floating_focus(window, cx) {
                        let root = view.root.clone();
                        let latched = root
                            .update(cx, |root, _| {
                                let was = root.pane_escape_latched;
                                root.pane_escape_latched = true;
                                was
                            })
                            .unwrap_or(true);
                        if !latched {
                            view.handle_escape(window, cx, false);
                        }
                        cx.stop_propagation();
                    }
                }),
            )
            .flex()
            .flex_col()
            .gap_1()
            .w_full()
            .h_full()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .when(self.draft.is_some(), |panel| panel.p_3())
            .when(self.draft.is_none(), |panel| {
                panel.p(px(browse_metrics.window_padding))
            })
            .overflow_hidden();
        let browse_button_height = px(browse_metrics.row_min_height);
        let browse_height = self.draft.is_none().then_some(browse_button_height);
        let presentation_action = if self.popout {
            self.native_dock_button(browse_height, cx)
        } else {
            self.request_popout_button(self.floating_workspace_key(), self.floating_mount_identity(), browse_height, cx)
        };
        if let Some(message) = &self.message {
            panel = panel.child(
                div()
                    .id("quick-notes-status")
                    .flex_shrink_0()
                    .w_full()
                    .max_h(px(24.0))
                    .overflow_y_scroll()
                    .child(Label::new(message.clone())),
            );
        }
        if self.loading {
            panel = panel.child(Label::new("Loading notes…"));
        }
        if self.draft.is_some() {
            panel = panel
                .child(Label::new("Edit note").id("quick-notes-edit-heading"))
                .child(self.jump.core.wrap_filling(self.draft_textarea(&body, cx), "edit/body".into(),
                    "Note text", JumpKind::TextEntry, 0, draft.clone(), cx))
                .child(
                    div()
                        .flex()
                        .flex_shrink_0()
                        .gap_2()
                        .child(self.jump.button(
                            Button::new("quick-notes-save")
                                .label("Save")
                                .disabled(self.pending || self.rehosting)
                                .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                            JumpControl::Save, &draft, cx,
                        ))
                        .child(self.jump.button(
                            Button::new("quick-notes-cancel")
                                .label("Cancel")
                                .disabled(self.pending || self.rehosting)
                                .on_click(cx.listener(|view, _, window, cx| {
                                     if view.current(window, cx) && !view.pending {
                                         view.draft = None;
                                         view.message = None;
                                         view.settle_deferred_reload(cx);
                                         view.filter.focus_handle(cx).focus(window, cx);
                                         cx.notify();
                                     }
                                })),
                            JumpControl::Cancel, &draft, cx,
                        ))
                        .child(presentation_action),
                );
        } else {
            let text_scale = browse_metrics.body_text_size / 14.;
            let title_size = px(browse_metrics.body_text_size);
            let title_line = px(16. * text_scale);
            let detail_size = px(browse_metrics.small_text_size);
            let detail_line = px(14. * text_scale);
            let filter_height = px(24. * text_scale);
            let rows = self.rows.clone();
            let filtered = self.filtered.clone();
            let count = filtered.len();
            let metrics = (browse_metrics.body_text_size, browse_metrics.small_text_size, self.note_settings.backlinks_enabled);
            if list_scroll.item_count() != count {
                reset_browse_list(&list_scroll, count);
            } else if self.row_metrics != Some(metrics) {
                list_scroll.remeasure();
            }
            self.row_metrics = Some(metrics);
            // Variable-height lists also render overscan rows. Resolve Tab against
            // the visible viewport when pressed, after scrolling has settled.
            let headers = self.jump.headers.clone();
            let filter_tab_target = headers.clone();
            let filter_scroll = list_scroll.clone();
            let filter_focus = filter.focus_handle(cx);
            let weak = cx.entity().downgrade();
            let issuing_filter = filter.read(cx).value().to_string();
            let mount = self.mount.clone();
            let version = self.version;
            panel = panel
                .child(
                    div().flex().flex_wrap().flex_shrink_0().gap_1()
                        .child(self.jump.button(
                            Button::new("quick-notes-add")
                                .label("Add Note")
                                .small()
                                .h(browse_button_height)
                                .disabled(!controls_enabled)
                                .on_click(cx.listener(|view, _, window, cx| view.begin_edit(None, window, cx))),
                            JumpControl::Add, &draft, cx,
                        ))
                        .child(self.jump.button(
                            Button::new("quick-notes-unused-assets").label("Unused Assets").small()
                                .h(browse_button_height)
                                .disabled(!controls_enabled)
                                .on_click(cx.listener(|view, _, window, cx| view.open_unused_assets(window, cx))),
                            JumpControl::Assets, &draft, cx,
                        ))
                        .children(self.note_settings.templates_enabled.then(|| self.jump.button(
                            Button::new("quick-notes-templates").label("Templates").small()
                                .h(browse_button_height)
                                .disabled(!controls_enabled)
                                .on_click(cx.listener(|view, _, window, cx| view.open_templates(window, cx))),
                            JumpControl::Templates, &draft, cx,
                        )))
                        .child(self.jump.button(
                            Button::new("quick-notes-close")
                                .label("Close")
                                .small()
                                .h(browse_button_height)
                                .disabled(!controls_enabled)
                                .on_click(cx.listener(|view, _, window, cx| view.close(window, cx))),
                            JumpControl::Close, &draft, cx,
                        ))
                        .child(presentation_action),
                )
                .child(
                    div().flex().flex_col().flex_shrink_0().gap_1()
                        .child(Label::new("Search").line_height(title_line))
                        .child(self.jump.core.wrap(Input::new(&filter).small().h(filter_height).w_full().bg(cx.theme().background).aria_label("Search notes"),
                            "search".into(), "Search notes", JumpKind::TextEntry, jump::SEARCH_ORDER, draft.clone(), cx))
                        .capture_key_down(move |event: &KeyDownEvent, window, app| {
                            if !event.is_held && event.keystroke.key == "tab"
                                && event.keystroke.modifiers == Modifiers::default()
                                && filter_focus.is_focused(window)
                                && let Some(header) = filter_tab_target.borrow()
                                    .range(filter_scroll.logical_scroll_top().item_ix..)
                                    .find_map(|(&index, (focus, height))| {
                                        let row = filter_scroll.bounds_for_item(index)?;
                                        let viewport = filter_scroll.viewport_bounds();
                                        (row.top() < viewport.bottom() && row.top() + *height > viewport.top())
                                            .then(|| focus.clone())
                                    })
                            {
                                header.focus(window, app);
                                window.prevent_default();
                                app.stop_propagation();
                            }
                        }),
                );
            let controls_enabled = controls_enabled;
            let focus_ring = cx.theme().ring;
            let muted = cx.theme().muted_foreground;
            let show_backlinks = self.note_settings.backlinks_enabled;
            let list = gpui_kit::list(list_scroll, move |index, window, app| {
                let Some(&row_index) = filtered.get(index) else { return Empty.into_any_element(); };
                let Some(row) = rows.get(row_index) else { return Empty.into_any_element(); };
                let receipt = BrowseNoteReceipt {
                    mount: mount.clone(),
                    version,
                    filter: issuing_filter.clone(),
                    note: row.note.clone(),
                };
                let title = row.note.alias.as_ref().unwrap_or(&row.note.title).clone();
                let state = window.use_keyed_state(
                    SharedString::from(format!("quick-note-focus:{}", row.note.slug)),
                    app,
                    |_, cx| cx.focus_handle().tab_stop(true),
                );
                let focus = state.read(app).clone();
                let visible_headers = headers.clone();
                let tab_focus = focus.clone();
                let pointer_focus = focus.clone();
                let key_focus = focus.clone();
                let pointer_owner = weak.clone();
                let keyboard_owner = weak.clone();
                let keyboard_receipt = receipt.clone();
                let origin = Rc::new(std::cell::Cell::new(None));
                let anchor = origin.clone();
                let hover_rows = rows.clone();
                let header = div()
                    .id(("quick-note-header", row_index))
                    .tooltip(move |_, cx| {
                        let text = hover_rows[row_index].hover_text().to_owned();
                        cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(text)).into()
                    })
                    .role(Role::Button)
                    .track_focus(&focus)
                    .tab_index(0)
                    .flex()
                    .flex_col()
                    .min_w(px(0.0))
                    .relative()
                    .border_1()
                    .border_color(gpui::transparent_black())
                    .focus_visible(move |style| style.border_color(focus_ring))
                    .child(canvas(move |bounds, _, _| {
                        anchor.set(Some(bounds.origin));
                        if controls_enabled {
                            visible_headers.borrow_mut().insert(index, (tab_focus.clone(), bounds.size.height));
                        }
                    }, |_, _, _, _| {})
                        .absolute().top_0().left_0().w_full().h_full())
                    .capture_key_down(move |event: &KeyDownEvent, window, app| {
                        if event.is_held || !controls_enabled || !key_focus.is_focused(window) {
                            return;
                        }
                        let modifiers = event.keystroke.modifiers;
                        let key = event.keystroke.key.as_str();
                        if modifiers == Modifiers::default() && matches!(key, "enter" | "space") {
                            let _ = keyboard_owner.update(app, |view, cx| {
                                view.activate_browse_note(keyboard_receipt.clone(), BrowseNoteAction::Open, window, cx);
                                window.prevent_default();
                                cx.stop_propagation();
                            });
                        } else if key == "f10" && modifiers.shift && !modifiers.control
                            && !modifiers.alt && !modifiers.platform
                            && let Some(position) = origin.get()
                        {
                            let _ = keyboard_owner.update(app, |view, cx| {
                                if view.open_browse_menu(keyboard_receipt.clone(), position, window, cx) {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                }
                            });
                        }
                    })
                    .on_mouse_down(MouseButton::Left, move |_, window, app| {
                        if controls_enabled {
                            pointer_focus.focus(window, app);
                        }
                    })
                    .on_mouse_down(MouseButton::Right, move |event, window, app| {
                        let _ = pointer_owner.update(app, |view, cx| {
                            if view.open_browse_menu(receipt.clone(), event.position, window, cx) {
                                window.prevent_default();
                                cx.stop_propagation();
                            }
                        });
                    })
                    .child(
                        Label::new(title).text_size(title_size).line_height(title_line).whitespace_normal(),
                    )
                    .child(
                        Label::new(row.metadata(show_backlinks)).text_size(detail_size).line_height(detail_line)
                            .text_color(muted).whitespace_normal(),
                    );
                let Some(view) = weak.upgrade() else { return Empty.into_any_element(); };
                let header = view.read(app).jump.row(header, index, draft.clone(), app);
                browse_row(row_index, header, (!row.preview.is_empty()).then(|| {
                    Label::new(row.preview.clone()).text_size(detail_size).line_height(detail_line)
                        .whitespace_normal().text_color(muted).id(("quick-note-preview", row_index))
                        .into_any_element()
                }))
            })
            .flex_1()
            .min_h(px(0.0))
            .w_full();
            panel = panel.child(div().id("quick-notes-list").flex().flex_col().flex_1().min_h_0().child(list));
        }
        panel.children(publisher).children(self.render_context_menu(window, cx))
    }
}

impl RootWindow {
    pub(super) fn quick_notes_native_note_open_current(
        &self,
        receipt: &quick_notes_host::NativeNoteOpenReceipt,
        window: Option<&Window>,
        cx: &App,
        require_focus: bool,
        require_foreground: bool,
    ) -> bool {
        (receipt.open_attempt == 0
            || quick_notes_host::native_note_open_generations_current(
                receipt.open_attempt,
                self.note_open_epoch.load(Ordering::Acquire),
                receipt.issued_projection_generation,
                receipt.projection_generation.load(Ordering::Acquire),
            ))
            && receipt.host.window == receipt.window.window_id()
            && self.quick_notes_popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == receipt.host.window
                    && popup.native == Some(receipt.native)
            })
            && self.quick_notes_view.as_ref().is_some_and(|view| {
                view.entity_id() == receipt.view
                    && view.read(cx).native_note_open_current(
                        receipt,
                        window,
                        cx,
                        require_focus,
                        require_foreground,
                    )
            })
    }

    pub(super) fn report_quick_notes_native_open_error(
        &mut self,
        receipt: &quick_notes_host::NativeNoteOpenReceipt,
        message: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        if receipt.open_attempt != 0
            && quick_notes_host::native_note_open_generations_current(
                receipt.open_attempt,
                self.note_open_epoch.load(Ordering::Acquire),
                receipt.issued_projection_generation,
                receipt.projection_generation.load(Ordering::Acquire),
            )
            && self.quick_notes_native_note_open_current(receipt, None, cx, false, false)
        {
            if let Some(view) = self.quick_notes_view.clone() {
                view.update(cx, |view, cx| view.report_host_message(message, cx));
            }
        }
    }

    pub(super) fn reveal_quick_notes_popup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let (Some(root_window), Some(popup), Some(view), Some(root_native)) = (
            self.root_window,
            self.quick_notes_popup.as_ref(),
            self.quick_notes_view.clone(),
            self.native_window,
        ) else {
            return false;
        };
        let Some(native) = popup.native else { return false; };
        let popup_window = popup.window;
        let receipt = view.read(cx).host_receipt();
        let Some(receipt) = receipt else { return false; };
        let view_is_current = {
            let view = view.read(cx);
            view.open
                && view.popout
                && !view.rehosting
                && !view.transition_pending
                && view.native_host_current(popup_window.window_id())
                && view.host_receipt().is_some_and(|current| receipt.matches(&current))
        };
        let visibility = self.root_visibility.clone();
        let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.restart_admission.clone();
        let Some(permit) = admission.admit() else { return true; };
        if !view_is_current
            || !native_window_is_valid(native)
            || current_foreground_identity() != Some(root_native.identity)
            || !json_utility::native_host_current(
                &visibility,
                visibility_revision,
                Some(root_native),
                false,
            )
            || window.window_handle().window_id() != root_window.window_id()
            || window.has_active_dialog(cx)
        {
            return true;
        }

        let root = cx.entity().downgrade();
        let authority = self.quick_notes_host_authority.clone();
        let worker_authority = authority.clone();
        let activation = view.read(cx).activation_revision.clone();
        let request = activation.fetch_add(1, Ordering::AcqRel).wrapping_add(1).max(1);
        let worker = activation.clone();
        let worker_receipt = receipt.clone();
        let worker_visibility = visibility.clone();
        let worker_admission = admission.clone();
        let entity = view.entity_id();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let activated = cx.background_executor().spawn(async move {
                activate_for_secondary_window_if(
                    &worker,
                    request,
                    native,
                    Some(root_native.identity),
                    &|| {
                        worker_receipt.mount.is_current()
                            && !worker_admission.is_fenced()
                            && native_window_is_valid(native)
                            && json_utility::native_host_current(
                                &worker_visibility,
                                visibility_revision,
                                Some(root_native),
                                false,
                            )
                            && worker_authority.current(&worker_receipt, popup_window.window_id())
                    },
                )
            }).await;
            if !activated
                || activation.load(Ordering::Acquire) != request
                || current_foreground_identity() != Some(native.identity)
            {
                return;
            }
            let exact = root.update(cx, |root, _| {
                root.quick_notes_view.as_ref().is_some_and(|current| current.entity_id() == entity)
                    && root.quick_notes_popup.as_ref().is_some_and(|current| {
                        current.window.window_id() == popup_window.window_id()
                            && current.native == Some(native)
                    })
                    && !root.restart_admission.is_fenced()
                    && root.quick_notes_host_authority.current(&receipt, popup_window.window_id())
                    && json_utility::native_host_current(
                        &root.root_visibility,
                        visibility_revision,
                        Some(root_native),
                        false,
                    )
                    && current_foreground_identity() == Some(native.identity)
            }).unwrap_or(false);
            if exact {
                let _ = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                    if receipt.mount.is_current()
                        && view.native_host_current(window.window_handle().window_id())
                        && !view.rehosting
                        && !window.has_active_dialog(cx)
                        && current_foreground_identity() == Some(native.identity)
                    {
                        view.focus_host(window, cx);
                    }
                });
            }
        }).detach();
        true
    }

    pub(super) fn refresh_note_feature_preferences(&mut self, cx: &mut Context<Self>) {
        self.search_catalog.refresh_note_features();
        let settings = &self.search_catalog.note_settings;
        self.note_editors.apply_view_settings(settings, cx);
        if let Some(view) = &self.quick_notes_view {
            view.update(cx, |view, cx| {
                view.note_settings.backlinks_enabled = settings.backlinks_enabled;
                view.note_settings.aliases_enabled = settings.aliases_enabled;
                view.note_settings.templates_enabled = settings.templates_enabled;
                view.context_menu = None;
                view.advance_open_projection_generation();
                cx.notify();
            });
        }
        self.refresh_provider_commands(cx);
    }

    pub(super) fn ensure_notes_owner(&mut self, _cx: &mut Context<Self>) {
        let effective = super::plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
        if !notes_owner_needed(
            effective.as_deref(),
            self.enabled_capabilities.as_ref(),
            self.search_catalog.providers.omni.settings().include_notes,
            self.dashboard_needs_notes(),
        ) {
            return;
        }
        let Some(mut reservation) = NoteReservation::acquire(self.search_catalog.providers.notes_started.clone()) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let owner = self.search_catalog.providers.notes_owner();
        let wake = self.search_catalog.providers.notes_wake.clone();
        let errors = self.search_catalog.providers.notes_error.clone();
        let settings = serde_json::to_value(self.search_catalog.note_features()).ok();
        let admission = self.restart_admission.clone();
        let worker_wake = wake.clone();
        let mut worker = self.search_catalog.providers.notes_worker.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let task = std::thread::Builder::new().name("gpui-notes-start".into()).spawn(move || {
            let _permit = permit;
            if admission.is_fenced() { return; }
            let callback_wake = worker_wake.clone();
            let mut plugin = NotePlugin::new_with_wake(move |result| {
                *errors
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = result.err();
                callback_wake.notify();
            });
            if let Some(settings) = settings {
                multi_launcher::plugin::Plugin::apply_settings(&mut plugin, &settings);
            }
            if admission.is_fenced() { return; }
            let plugin = Arc::new(plugin);
            *owner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(plugin);
            reservation.commit();
            worker_wake.notify();
        });
        match task { Ok(task) => worker.push(task), Err(error) => { log::error!("Could not start Notes owner: {error}"); } }
    }

    pub(super) fn start_notes_owner(&mut self, cx: &mut Context<Self>) {
        self.ensure_notes_owner(cx);
        let wake = self.search_catalog.providers.notes_wake.clone();
        cx.spawn(async move |weak, cx| {
            while wake.wait().await {
                if weak
                    .update(cx, |root, cx| {
                        if root.restart_admission.is_fenced() {
                            return;
                        }
                        if let Some(view) = root.quick_notes_view.clone() {
                            refresh_from_notes_wake(&view, cx);
                        }
                        root.note_editors.refresh_backlinks(cx);
                        root.refresh_dashboard_recent_notes(true, cx);
                        let query = root.query.read(cx).value().to_string();
                        let omni = root.omni_search_enabled() && super::omni_search::notes_enabled(
                            root.enabled_plugins.as_ref(),
                            root.enabled_capabilities.as_ref(),
                            root.search_catalog.providers.omni.settings().include_notes,
                        );
                        let link = super::link_search::provider_enabled(
                            root.enabled_plugins.as_ref(),
                            root.enabled_capabilities.as_ref(),
                        );
                        if notes_wake_reprojects(&query, omni, link)
                            || (root.todo_edit_search_enabled() && super::todo_links::is_query(&query))
                        {
                            if !(omni
                                && super::omni_search::is_omni_query(&query)
                                && root.external_launch.defer_notes_wake_for_omni())
                            {
                                let selection = BareNotesSelection::capture(&root.launcher_results, &query);
                                let pending_gesture = root.quick_notes_view.as_ref().is_some_and(|view| {
                                    let view = view.read(cx);
                                    view.gesture_open.is_some() && view.gesture_open_current(root, cx)
                                });
                                if pending_gesture {
                                    root.refresh_launcher_results_for_notes_wake(query, cx);
                                } else {
                                    root.refresh_launcher_results_with_viewport(query, false, cx);
                                }
                                if let Some(index) = selection.and_then(|s| s.index(&root.launcher_results)) {
                                    root.launcher_results.selected = Some(index);
                                    if let Some(child) = root.launcher_results.selected_scroll_child() {
                                        root.launcher_results_scroll.scroll_to_item(child);
                                    }
                                }
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn gesture_quick_notes_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> bool {
        !self.plugin_membership_uncertain && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "notes")
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_quick_notes_row_current(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_quick_notes(&mut self, receipt: gesture_query::GestureQuickNotesReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !receipt.current(self, cx) || self.notes_membership_pending()
            || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || checked_native_window(window).ok().flatten() != Some(native) || current_foreground_identity() != Some(native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(Some(&focus), window, cx)
            || !json_utility::native_host_current(&self.root_visibility, revision, Some(native), false) { return; }
        let source = utility_host::ColdUtilityOrigin { host: window.window_handle(), native, focus: focus.clone(), revision };
        let existing = self.quick_notes_view.clone();
        if let Some(popup) = &self.quick_notes_popup {
            let (Some(view), Some(target)) = (existing, popup.native) else { return; };
            let state = view.read(cx);
            let Some(host_receipt) = state.host_receipt() else { return; };
            let popup_window = popup.window;
            if !state.is_mounted_in(popup_window.window_id(), true) || state.rehosting || state.transition_pending
                || state.gesture_open.is_some() || !state.native_host_current(popup_window.window_id()) { return; }
            let mount = state.mount.clone();
            let target_current = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                let contexts = window.context_stack();
                !window.has_active_dialog(cx) && !window.has_active_prompt()
                    && !context_stack_has_primary(&contexts, "PopupMenu") && !context_stack_has_primary(&contexts, "Dialog")
                    && !context_stack_has_primary(&contexts, "AlertDialog")
                    && checked_native_window(window).ok().flatten() == Some(target)
                    && view.native_host_current(popup_window.window_id())
                    && view.host_receipt().is_some_and(|current| host_receipt.matches(&current))
            }).unwrap_or(false);
            if !target_current || !receipt.current(self, cx)
                || !self.quick_notes_view.as_ref().is_some_and(|v| v.entity_id() == view.entity_id())
                || !self.quick_notes_popup.as_ref().is_some_and(|p| p.window.window_id() == popup_window.window_id() && p.native == Some(target))
                || self.native_window != Some(native) || checked_native_window(window).ok().flatten() != Some(native)
                || current_foreground_identity() != Some(native.identity) || !window.is_window_active()
                || window.has_active_dialog(cx) || window.has_active_prompt() || self.root_menu_or_dialog_open(&window.context_stack())
                || !focus.is_focused(window) || !self.external_owner_is_current(Some(&focus), window, cx) { return; }
            let Some(permit) = self.restart_admission.admit() else { return; };
            if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(revision, true)
                && receipt.claim_admitted(&self.root_visibility)) != Some(true) { return; }
            let activation = view.read(cx).activation_revision.clone();
            let attempt = activation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
            let worker = receipt.clone();
            let visibility = self.root_visibility.clone();
            let worker_mount = mount.clone();
            let guard = Arc::new(move || notes_reveal_current(&worker_mount, &activation, attempt)
                && worker.worker_current(&visibility));
            let expected_host = host_receipt.clone();
            let owner = view.entity_id();
            self.reveal_hosted_popup_if_with_guard::<QuickNotesView>(window, cx, true, Some(guard),
                move |root, cx| {
                    receipt.current(root, cx) && !root.notes_membership_pending()
                        && root.quick_notes_view.as_ref().is_some_and(|v| {
                            let state = v.read(cx);
                            v.entity_id() == owner && !state.transition_pending && !state.rehosting
                                && state.gesture_open.is_none() && state.native_host_current(popup_window.window_id())
                        })
                        && root.quick_notes_popup.as_ref().is_some_and(|p| p.window == popup_window && p.native == Some(target))
                        && root.quick_notes_host_authority.current(&expected_host, popup_window.window_id())
                },
                move |view, window, cx| {
                    let contexts = window.context_stack();
                    if gesture_owns_notes_mount(&mount, &view.mount) && !view.transition_pending && view.gesture_open.is_none()
                        && view.native_host_current(popup_window.window_id())
                        && view.host_receipt().is_some_and(|current| host_receipt.matches(&current))
                        && !context_stack_has_primary(&contexts, "PopupMenu") && !context_stack_has_primary(&contexts, "Dialog")
                        && !context_stack_has_primary(&contexts, "AlertDialog") && !view.owns_floating_focus(window, cx) {
                        view.focus_host(window, cx);
                    }
                });
            drop(permit);
            return;
        }
        if existing.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.rehosting || view.transition_pending || view.gesture_open.is_some() || view.lost_recovery_pending()
                || if view.open { !view.is_mounted_in(window.window_handle().window_id(), false)
                    || !self.floating_workspace.is_mounted(view.floating_workspace_key(), view.floating_mount_identity()) }
                else { view.pending || view.draft.is_some()
                    || self.floating_workspace.mounted_identity(view.floating_workspace_key()).is_some() }
        }) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(revision, true)
            && receipt.claim_admitted(&self.root_visibility)) != Some(true) { return; }
        let was_open = existing.as_ref().is_some_and(|view| view.read(cx).open);
        let popout = !was_open && UtilityToolKey::parse("quick-notes").ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout));
        if !popout {
            self.open_quick_notes(window, cx);
            return;
        }
        let owner_ready = self.search_catalog.providers.notes_owner().lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner).is_some();
        if !owner_ready { self.ensure_notes_owner(cx); }
        let owner_ready = self.search_catalog.providers.notes_owner().lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner).is_some();
        if notes_owner_readiness(owner_ready, self.search_catalog.providers.notes_started.load(Ordering::Acquire))
            == NotesOwnerReadiness::Failed { return; }
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let view = if let Some(view) = existing.as_ref() {
            view.update(cx, |view, cx| view.reopen_attached(window, Some(native), cx));
            view.clone()
        } else {
            let root = cx.entity().downgrade();
            let authority = self.quick_notes_host_authority.clone();
            let visibility = self.root_visibility.clone();
            let admission = self.restart_admission.clone();
            let settings = self.search_catalog.note_settings.clone();
            let owner = self.search_catalog.providers.notes_owner();
            let error = self.search_catalog.providers.notes_error.clone();
            let wake = self.search_catalog.providers.notes_wake.clone();
            let controller = self.search_jump_mode.fresh();
            cx.new(|cx| QuickNotesView::new(window, cx, root, Some(native), authority, visibility, admission, settings, owner, error, wake, controller))
        };
        self.quick_notes_view = Some(view.clone());
        view.update(cx, |view, cx| {
            view.gesture_open = Some(GestureQuickNotesOpen { receipt, source, focus_lease: lease, _focus_guard: focus_guard,
                owner: cx.entity().entity_id(), mount: view.mount.clone(), fresh: existing.is_none() });
            // Publication may have raced the initial refresh. A wake starts a
            // pending load, and only its completion may start the rehost.
            if !view.loading { view.refresh(cx); }
        });
        drop(permit);
        cx.notify();
    }

    pub(super) fn open_quick_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.notes_membership_pending() || self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self
                .native_window
                .is_some_and(|native| current_foreground_identity() == Some(native.identity))
        {
            return;
        }
        if let Some(view) = self.quick_notes_view.clone() {
            let (provisional, transferring) = {
                let view = view.read(cx);
                (view.gesture_open.is_some(), view.rehosting || view.transition_pending || view.popout)
            };
            if provisional {
                if transferring { return; }
                // A normal open supersedes a waiting gesture. Retire its mount
                // before the normal owner reopens it.
                view.update(cx, |view, cx| view.rollback_gesture_open(cx));
            }
        }
        let attached_native = self.native_window;
        if self.quick_notes_popup.is_some()
            && self.quick_notes_view.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                view.open && view.popout && !view.rehosting
            })
        {
            self.reveal_quick_notes_popup(window, cx);
            return;
        }
        if self.quick_notes_view.as_ref().is_some_and(|view| view.read(cx).lost_recovery_pending()) {
            return;
        }
        let mut fresh = false;
        let view = if let Some(view) = &self.quick_notes_view {
            let view = view.clone();
            view.update(cx, |view, cx| {
                if !view.open {
                    view.reopen_attached(window, attached_native, cx);
                    fresh = true;
                }
                if view.draft.is_some() {
                    view.body.focus_handle(cx).focus(window, cx);
                } else {
                    view.filter.focus_handle(cx).focus(window, cx);
                }
            });
            view
        } else {
            let root = cx.entity().downgrade();
            let native = self.native_window;
            let visibility = self.root_visibility.clone();
            let admission = self.restart_admission.clone();
            let host_authority = self.quick_notes_host_authority.clone();
            let note_settings = self.search_catalog.note_settings.clone();
            let note_owner = self.search_catalog.providers.notes_owner();
            let reload_error = self.search_catalog.providers.notes_error.clone();
            let notes_wake = self.search_catalog.providers.notes_wake.clone();
            let controller = self.search_jump_mode.fresh();
            let view = cx.new(|cx| {
                QuickNotesView::new(
                    window,
                    cx,
                    root,
                    native,
                    host_authority,
                    visibility,
                    admission,
                    note_settings,
                    note_owner,
                    reload_error,
                    notes_wake,
                    controller,
                )
            });
            view.update(cx, |view, cx| {
                view.filter.focus_handle(cx).focus(window, cx)
            });
            self.quick_notes_view = Some(view.clone());
            fresh = true;
            view
        };
        let prefers_popout = fresh
            && UtilityToolKey::parse("quick-notes").ok().is_some_and(|key| {
                self.utility_presentations.preference(key)
                    == Some(RememberedPresentation::Popout)
            });
        if prefers_popout {
            let query = self.query.read(cx).value().to_string();
            view.update(cx, |view, cx| view.request_preferred_popout(window, query, cx));
            cx.notify();
            return;
        }
        let (key, mount) = {
            let view = view.read(cx);
            (view.floating_workspace_key(), view.floating_mount_identity())
        };
        self.floating_workspace.mount(key, mount);
        self.raise_floating_workspace_window(key, mount, window, cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::super::note_editor;
    use super::{
        Draft, HashWakeSignal, NotePlugin, browse_menu_optional_actions, browse_todo_menu_item, browse_todo_menu_label,
        current_provider, draft_blocks, fit_browse_context_menu, notes_owner_needed,
        notes_wake_reprojects, row_receipt_current, stage_list_scroll,
    };
    use gpui_kit::{
        Entity, Focusable as _, Modifiers, Window, component::menu::PopupMenu, div, prelude::*, px,
        size,
    };
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;

    struct BrowseTodoMenuHost {
        menu: Option<Entity<PopupMenu>>,
        todos: Vec<super::TodoEntry>,
        selected: std::rc::Rc<std::cell::RefCell<Option<super::BrowseNoteAction>>>,
    }

    impl BrowseTodoMenuHost {
        fn open_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
            let todos = std::mem::take(&mut self.todos);
            let selected = self.selected.clone();
            let menu = PopupMenu::build(window, cx, move |menu, window, _| {
                let mut menu = fit_browse_context_menu(menu, window)
                    .item(note_editor::context_menu_item("Open").on_click(|_, _, _| {}))
                    .separator()
                    .label("Link to todo");
                for todo in todos {
                    menu = menu.item(browse_todo_menu_item(todo, selected.clone()));
                }
                menu
            });
            menu.focus_handle(cx).focus(window, cx);
            self.menu = Some(menu);
            cx.notify();
        }
    }

    impl Render for BrowseTodoMenuHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let mut root = div().size_full();
            if let Some(menu) = &self.menu {
                root = root.child(note_editor::context_menu_rows(menu.clone()));
            }
            root
        }
    }

    fn browse_test_todo(id: &str, text: &str) -> multi_launcher::plugins::todo::TodoEntry {
        multi_launcher::plugins::todo::TodoEntry {
            id: id.into(),
            text: text.into(),
            done: false,
            priority: 0,
            tags: Vec::new(),
            entity_refs: Vec::new(),
        }
    }

    #[test]
    fn browse_menu_optional_actions_follow_stock_enablement_and_order() {
        let labels = |aliases_enabled, templates_enabled| {
            browse_menu_optional_actions(aliases_enabled, templates_enabled)
                .into_iter()
                .map(|(label, _)| label)
                .collect::<Vec<_>>()
        };

        assert_eq!(labels(false, false), Vec::<&str>::new());
        assert_eq!(labels(true, false), ["Manage aliases"]);
        assert_eq!(labels(false, true), ["Create note from template"]);
        assert_eq!(
            labels(true, true),
            ["Manage aliases", "Create note from template"]
        );
    }

    #[test]
    fn compact_browse_todo_menu_wraps_unicode_and_keeps_last_exact_action_reachable() {
        const LONG_LABEL: &str = concat!(
            "@todo:last-π ",
            "λλλλλλλλλλ",
            "λλλλλλλλλλ",
            "λλλλλλλλλλ",
            "λλλλλλλλλλ",
            "λλλλλλλλλλ",
            "λλλλλλλλλλ",
            "λλλλλλλλλλ",
            "λλλλλλλλλλ",
        );
        const FIRST_LABEL: &str = "@todo:1 Task";
        const SECOND_LABEL: &str = "@todo:2 Next";

        let first = browse_test_todo("1", "Task");
        let second = browse_test_todo("2", "Next");
        let long_text = LONG_LABEL.strip_prefix("@todo:last-π ").unwrap();
        let last = browse_test_todo("last-π", long_text);
        assert_eq!(browse_todo_menu_label(&last), LONG_LABEL);

        let todos = vec![
            first,
            second,
            browse_test_todo("third", "Third todo"),
            browse_test_todo("fourth", "Fourth todo"),
            browse_test_todo("fifth", "Fifth todo"),
            browse_test_todo("sixth", "Sixth todo"),
            browse_test_todo("seventh", "Seventh todo"),
            last.clone(),
        ];
        let selected = std::rc::Rc::new(std::cell::RefCell::new(None));
        let selected_for_host = selected.clone();
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);

        let handle = app.open_window(size(px(200.0), px(150.0)), move |_, _| {
            BrowseTodoMenuHost {
                menu: None,
                todos,
                selected: selected_for_host,
            }
        });
        let mut visual = gpui_test::VisualTestContext::from_window(handle.into(), &app);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        handle
            .update(&mut app, |view, window, cx| view.open_menu(window, cx))
            .unwrap();
        visual.update(|window, cx| window.draw(cx).clear(cx));

        let short_first = visual
            .debug_bounds(FIRST_LABEL)
            .expect("the first Todo label should be laid out");
        let short_second = visual
            .debug_bounds(SECOND_LABEL)
            .expect("the second Todo label should be laid out");
        let rem_size = visual.update(|window, _| window.rem_size());
        let short_row_height = gpui_kit::rems(1.875).to_pixels(rem_size);
        let row_gap = gpui_kit::rems(0.125).to_pixels(rem_size);
        assert_eq!(short_first.size.height, short_row_height);
        assert_eq!(short_second.size.height, short_row_height);
        assert_eq!(
            short_second.origin.y - short_first.origin.y,
            short_row_height + row_gap,
            "short Todo rows keep the existing compact menu pitch",
        );

        let long_before_scroll = visual
            .debug_bounds(LONG_LABEL)
            .expect("the final long Todo label should be laid out");
        let viewport = visual.update(|window, _| window.viewport_size());
        assert!(
            long_before_scroll.size.height > short_row_height,
            "a long unbroken Unicode label must wrap instead of clipping horizontally: \
             label={long_before_scroll:?}, short_row_height={short_row_height:?}, viewport={viewport:?}",
        );
        assert!(
            long_before_scroll.origin.x + long_before_scroll.size.width <= viewport.width - px(8.0),
            "the label must fit inside the compact host's menu viewport: \
             label={long_before_scroll:?}, viewport={viewport:?}",
        );

        visual.simulate_keystrokes("down down down down down down down down down");
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let last_bounds = visual
            .debug_bounds(LONG_LABEL)
            .expect("the final Todo label should remain addressable after scrolling");
        let viewport = visual.update(|window, _| window.viewport_size());
        assert!(
            last_bounds.origin.y >= px(0.0)
                && last_bounds.origin.y + last_bounds.size.height <= viewport.height - px(8.0),
            "keyboard navigation must scroll the final Todo row into view",
        );
        visual.simulate_click(last_bounds.center(), Modifiers::default());

        assert!(
            matches!(
                selected.borrow().as_ref(),
                Some(super::BrowseNoteAction::LinkTodo(todo)) if todo == &last
            ),
            "pointer activation must retain the exact final Todo identity",
        );
    }

    #[test]
    fn quick_notes_virtual_rows_measure_wrapped_previews_and_short_neighbors() {
        struct BrowseHost(gpui_kit::ListState);
        impl Render for BrowseHost {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                gpui_kit::list(self.0.clone(), |index, _, _| {
                    super::browse_row(index, div().h(px(35.)), (index == 0).then(|| {
                        super::Label::new("long preview ".repeat(9))
                            .text_size(px(16.)).line_height(px(20.)).whitespace_normal()
                            .into_any_element()
                    }))
                }).size_full()
            }
        }
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let list = super::browse_list(2);
        let hosted = list.clone();
        let handle = app.open_window(size(px(160.), px(640.)), move |_, _| BrowseHost(hosted));
        let mut visual = gpui_test::VisualTestContext::from_window(handle.into(), &app);
        visual.update(|window, cx| window.draw(cx).clear(cx));
        let tall = list.bounds_for_item(0).unwrap();
        let short = list.bounds_for_item(1).unwrap();
        assert!(tall.size.height > px(92.));
        assert!(short.size.height < px(92.));
        assert!(short.top() >= tall.bottom());
    }

    #[test]
    fn staged_list_scroll_does_not_share_prepaint_clamping_with_source() {
        let source = super::browse_list(12);
        let anchor = gpui_kit::ListOffset { item_ix: 7, offset_in_item: px(23.) };
        source.scroll_to(anchor);
        let staged = stage_list_scroll(&source);
        assert_eq!(staged.logical_scroll_top(), anchor);
        super::reset_browse_list(&staged, 3);
        assert_eq!(staged.logical_scroll_top(), gpui_kit::ListOffset { item_ix: 2, offset_in_item: px(0.) });
        assert_eq!(source.item_count(), 12);
        assert_eq!(source.logical_scroll_top(), anchor);
        super::reset_browse_list(&staged, 0);
        assert_eq!(staged.logical_scroll_top(), gpui_kit::ListOffset::default());
    }

    #[test]
    fn quick_notes_close_requires_exact_control_w() {
        let control = Modifiers { control: true, ..Modifiers::default() };
        assert!(super::close_shortcut("w", control));
        assert!(!super::close_shortcut("w", Modifiers::default()));
        assert!(!super::close_shortcut("w", Modifiers { shift: true, ..control }));
        assert!(!super::close_shortcut("w", Modifiers { alt: true, ..control }));
        assert!(!super::close_shortcut("w", Modifiers { platform: true, ..control }));
        assert!(!super::close_shortcut("s", control));
    }

    #[test]
    fn bare_notes_wake_retains_only_the_exact_selected_provider_action() {
        use super::{BareNotesSelection, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        let row = |action| LauncherSearchResult {
            action, origin: LauncherResultOrigin::Provider("notes".into()),
            display_label: None, hide_description: false,
        };
        let before = multi_launcher::plugins::note::note_root_actions(false, false);
        let after = multi_launcher::plugins::note::note_root_actions(false, true);
        let mut results = LauncherSearchResults::default();
        results.replace("note".into(), before.into_iter().map(row).collect(), Default::default(), 2);
        assert!(BareNotesSelection::capture(&results, "note").is_none());
        let index = results.actions.iter().position(|r| r.action.action == "query:note new ").unwrap();
        results.selected = Some(index);
        assert!(BareNotesSelection::capture(&results, "notes").is_none());
        let selection = BareNotesSelection::capture(&results, "note").unwrap();
        results.replace("note".into(), after.into_iter().map(row).collect(), Default::default(), 2);
        assert_eq!(selection.index(&results), Some(index + 1));
        results.selected = Some(index + 1);
        results.actions[index + 1].origin = LauncherResultOrigin::CachedCommand;
        assert_eq!(selection.index(&results), None);
        assert!(BareNotesSelection::capture(&results, "note").is_none());
        results.actions[index + 1].origin = LauncherResultOrigin::Provider("notes".into());
        results.actions[index + 1].action.label.push('!');
        assert_eq!(selection.index(&results), None);
        results.query = "note rm Alpha".into();
        assert!(BareNotesSelection::capture(&results, "note rm Alpha").is_none());
    }

    #[::core::prelude::v1::test]
    fn notes_wake_preserves_only_the_identical_complete_projection() {
        use super::{LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        use std::sync::atomic::Ordering;
        let row = |action| LauncherSearchResult {
            action, origin: LauncherResultOrigin::Provider("notes".into()), display_label: None, hide_description: false,
        };
        let first = row(multi_launcher::plugins::note::quick_notes_action());
        let mut second = first.clone();
        second.action.label.push('!');
        let base_layout = Default::default();
        let mut results = LauncherSearchResults::default();
        results.replace("note".into(), vec![first.clone(), second.clone()], base_layout, 2);
        let generation = results.generation;
        results.selected = Some(0);
        results.replace_from_notes_wake("note".into(), vec![first.clone(), second.clone()], base_layout, 2);
        assert_eq!(results.generation, generation);
        assert_eq!(results.generation_signal.load(Ordering::Acquire), generation);
        assert_eq!(results.selected, None);
        let mut changed_layout = base_layout;
        changed_layout.grid = !changed_layout.grid;
        for (query, actions, layout, jump) in [
            ("notes", vec![first.clone(), second.clone()], base_layout, 2),
            ("note", vec![second.clone(), first.clone()], base_layout, 2),
            ("note", vec![first.clone()], base_layout, 2),
            ("note", vec![first.clone(), second.clone()], changed_layout, 2),
            ("note", vec![first.clone(), second.clone()], base_layout, 3),
        ] {
            let mut changed = LauncherSearchResults::default();
            changed.replace("note".into(), vec![first.clone(), second.clone()], base_layout, 2);
            let previous = changed.generation;
            changed.replace_from_notes_wake(query.into(), actions, layout, jump);
            assert_ne!(changed.generation, previous);
            assert_eq!(changed.generation_signal.load(Ordering::Acquire), changed.generation);
        }
        results.replace("note".into(), vec![first, second], base_layout, 2);
        assert_ne!(results.generation, generation);
    }

    #[::core::prelude::v1::test]
    fn notes_reveal_expires_on_new_activation_or_retired_mount() {
        use super::{AtomicU64, Ordering, notes_reveal_current, utility_mount::MountOwner};
        let owner = MountOwner::default();
        let mount = owner.attach();
        let activation = AtomicU64::new(2);
        assert!(notes_reveal_current(&mount, &activation, 2));
        activation.store(3, Ordering::Release);
        assert!(!notes_reveal_current(&mount, &activation, 2));
        owner.retire();
        assert!(!notes_reveal_current(&mount, &activation, 3));
    }

    #[::core::prelude::v1::test]
    fn gesture_notes_waits_for_publication_and_retires_only_its_exact_mount() {
        use super::{gesture_owns_notes_mount, notes_owner_readiness, utility_mount::MountOwner, NotesOwnerReadiness};
        assert_eq!(notes_owner_readiness(false, true), NotesOwnerReadiness::Pending);
        assert_eq!(notes_owner_readiness(false, false), NotesOwnerReadiness::Failed);
        assert_eq!(notes_owner_readiness(true, true), NotesOwnerReadiness::Ready);
        assert_eq!(notes_owner_readiness(true, false), NotesOwnerReadiness::Ready);
        let owner = MountOwner::default();
        let provisional = owner.attach();
        assert!(gesture_owns_notes_mount(&provisional, &provisional));
        owner.retire();
        let ordinary = owner.attach();
        assert!(!gesture_owns_notes_mount(&provisional, &ordinary));
        assert!(gesture_owns_notes_mount(&ordinary, &ordinary));
        let other_owner = MountOwner::default().attach();
        assert!(!gesture_owns_notes_mount(&ordinary, &other_owner));
    }

    #[::core::prelude::v1::test]
    fn gesture_quick_notes_requires_exact_first_published_row_and_routed_provider() {
        use super::{gesture_quick_notes_row_current, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        for query in ["note", "  NoTeS\t", "kind:note note"] {
            let row = LauncherSearchResult {
                action: multi_launcher::plugins::note::quick_notes_action(),
                origin: LauncherResultOrigin::Provider("notes".into()),
                display_label: None,
                hide_description: false,
            };
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 3;
            results.actions = vec![row.clone(), row.clone()];
            assert!(gesture_quick_notes_row_current(&results, query, &row, 3, None, None));
            assert!(!gesture_quick_notes_row_current(&results, query, &row, 2, None, None));
            assert!(!gesture_quick_notes_row_current(&results, "note list", &row, 3, None, None));
            assert!(!gesture_quick_notes_row_current(&results, query, &row, 3, Some(&HashSet::new()), None));
            let caps = HashMap::from([("notes".into(), Vec::new())]);
            assert!(!gesture_quick_notes_row_current(&results, query, &row, 3, None, Some(&caps)));
            let mut forged = row.clone();
            forged.display_label = Some("Other".into());
            assert!(!gesture_quick_notes_row_current(&results, query, &forged, 3, None, None));
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            results.actions[0] = forged.clone();
            assert!(!gesture_quick_notes_row_current(&results, query, &forged, 3, None, None));
            forged = row.clone();
            forged.action.action = "note:open".into();
            results.actions[0] = forged.clone();
            assert!(!gesture_quick_notes_row_current(&results, query, &forged, 3, None, None));
            results.actions = vec![forged, row.clone()];
            assert!(!gesture_quick_notes_row_current(&results, query, &row, 3, None, None));
        }
    }

    #[test]
    fn bare_notes_admission_rejects_typed_disabled_and_forged_rows() {
        let action = multi_launcher::plugins::note::quick_notes_action();
        assert!(current_provider("NoTeS", &action, None, None));
        let routed = super::super::search_providers::search_routed(
            [&super::super::search_providers::QuickNotesBare::default()
                as &dyn multi_launcher::plugin::Plugin],
            "kind:note note",
            None,
            None,
        );
        assert!(routed.len() > 1);
        assert_eq!(routed[0].1, action);
        assert!(current_provider("kind:note note", &routed[0].1, None, None));
        assert!(!current_provider("note list", &action, None, None));
        assert!(!current_provider(
            "note",
            &action,
            Some(&HashSet::new()),
            None
        ));
        assert!(!current_provider(
            "note",
            &action,
            None,
            Some(&HashMap::from([("notes".into(), vec![])]))
        ));
        let mut forged = action;
        forged.args = Some("other".into());
        assert!(!current_provider("note", &forged, None, None));
    }

    #[test]
    fn notes_start_reservation_is_single_and_failed_start_is_retryable() {
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let first = super::NoteReservation::acquire(flag.clone()).unwrap();
        assert!(super::NoteReservation::acquire(flag.clone()).is_none());
        drop(first);
        let mut second = super::NoteReservation::acquire(flag.clone()).unwrap();
        second.commit();
        drop(second);
        assert!(super::NoteReservation::acquire(flag).is_none());
    }

    #[test]
    fn omni_notes_owner_and_wake_are_independent_of_direct_gate() {
        let enabled = HashSet::from(["omni_search".to_owned()]);
        assert!(notes_owner_needed(Some(&enabled), None, true, false));
        let initially_disabled = HashMap::from([("omni_search".to_owned(), Vec::new())]);
        assert!(!super::super::omni_search::notes_enabled(
            Some(&enabled),
            Some(&initially_disabled),
            true
        ));
        assert!(notes_owner_needed(
            Some(&enabled),
            Some(&initially_disabled),
            true,
            false,
        ));
        assert!(super::super::omni_search::notes_enabled(
            Some(&enabled),
            None,
            true
        ));
        let none = HashSet::new();
        let direct = HashSet::from(["notes".to_owned()]);
        assert!(!notes_owner_needed(Some(&enabled), None, false, false));
        assert!(!notes_owner_needed(Some(&none), None, true, false));
        assert!(notes_owner_needed(Some(&direct), None, false, false));
        assert!(notes_owner_needed(Some(&none), None, false, true));
        assert!(notes_wake_reprojects("kind:omni o missing", true, false));
        assert!(!notes_wake_reprojects("o missing", false, false));
        assert!(!notes_wake_reprojects("= 2+2", true, false));
    }

    #[test]
    fn link_only_notes_owner_and_wake_follow_search_capability() {
        let enabled = HashSet::from(["link".to_owned()]);
        let disabled = HashMap::from([("link".to_owned(), Vec::new())]);
        assert!(notes_owner_needed(Some(&enabled), None, false, false));
        assert!(!notes_owner_needed(Some(&enabled), Some(&disabled), false, false));
        let query = "kind:link link link://note/parity-link-note#method";
        assert!(notes_wake_reprojects(query, false, true));
        assert!(!notes_wake_reprojects(query, false, false));
        assert!(!notes_wake_reprojects("link", false, true));
        assert!(!notes_wake_reprojects("link link://todo/42", false, true));
        assert!(!notes_wake_reprojects("linked item", false, true));
    }

    #[test]
    fn draft_and_row_receipts_reject_pending_dirty_and_stale() {
        assert!(!draft_blocks(false, Some("saved"), "saved"));
        assert!(draft_blocks(false, Some("saved"), "changed"));
        assert!(draft_blocks(true, Some("saved"), "saved"));
        let owner = super::super::utility_mount::MountOwner::default();
        let mount = owner.attach();
        assert!(row_receipt_current(&mount, &mount, 1, 1, "a", "a"));
        assert!(!row_receipt_current(&mount, &mount, 1, 2, "a", "a"));
        assert!(!row_receipt_current(&mount, &mount, 1, 1, "a", "b"));
        owner.retire();
        assert!(!row_receipt_current(&mount, &mount, 1, 1, "a", "a"));
    }

    fn note(slug: &str, path: &str) -> super::Note {
        super::Note {
            title: slug.into(),
            path: path.into(),
            content: format!("# {slug}"),
            tags: vec![],
            links: vec![],
            slug: slug.into(),
            alias: None,
            aliases: vec![],
            entity_refs: vec![],
        }
    }

    #[test]
    fn note_feature_metadata_uses_current_backlink_preference_for_retained_rows() {
        let row = super::Row {
            note: note("alpha", "alpha.md"),
            search: String::new(),
            preview: String::new(),
            backlinks: 3,
            checkboxes: 2,
        };
        assert!(row.metadata(true).contains("3 backlinks"));
        assert_eq!(row.hover_text(), "# alpha");
        assert!(!row.metadata(false).contains("backlinks"));
        assert!(row.metadata(false).contains("2 checkboxes"));
        assert!(row.metadata(true).contains("3 backlinks"));
    }

    #[test]
    fn quick_note_open_receipt_keeps_exact_row_and_rejects_replaced_projection() {
        let owner = super::super::utility_mount::MountOwner::default();
        let mount = owner.attach();
        let expected = note("alpha", "alpha.md");
        let rows = vec![super::Row {
            note: expected.clone(),
            search: "alpha meeting notes".into(),
            preview: "meeting notes".into(),
            backlinks: 0,
            checkboxes: 0,
        }];
        assert_eq!(rows[0].hover_text(), "meeting notes");
        assert!(super::open_row_receipt_current(
            &mount,
            &mount,
            7,
            7,
            "meet",
            "meet",
            &rows,
            &expected,
        ));
        assert!(!super::open_row_receipt_current(
            &mount,
            &mount,
            7,
            7,
            "meet",
            "meet",
            &rows,
            &note("alpha", "replacement.md"),
        ));
        assert!(!super::open_row_receipt_current(
            &mount,
            &mount,
            7,
            8,
            "meet",
            "meet",
            &rows,
            &expected,
        ));
        assert!(!super::open_row_receipt_current(
            &mount,
            &mount,
            7,
            7,
            "meet",
            "other",
            &rows,
            &expected,
        ));
        let _replacement = owner.attach();
        assert!(!super::open_row_receipt_current(
            &mount,
            &mount,
            7,
            7,
            "meet",
            "meet",
            &rows,
            &expected,
        ));
    }

    #[test]
    fn dirty_quick_note_draft_blocks_close_until_unchanged_or_pending_write_settles() {
        assert!(!draft_blocks(false, Some("saved"), "saved"));
        assert!(draft_blocks(false, Some("saved"), "changed"));
        assert!(draft_blocks(true, Some("saved"), "saved"));
        assert!(draft_blocks(false, Some(""), "new note"));
    }

    struct QuickNotesWakeHost {
        view: Entity<super::QuickNotesView>,
    }

    impl QuickNotesWakeHost {
        fn new(
            window: &mut Window,
            cx: &mut Context<Self>,
            note_owner: Arc<std::sync::Mutex<Option<Arc<NotePlugin>>>>,
            reload_error: Arc<std::sync::Mutex<Option<String>>>,
            notes_wake: Arc<HashWakeSignal>,
        ) -> Self {
            let view = cx.new(|cx| {
                super::QuickNotesView::new(
                    window,
                    cx,
                    super::super::WeakEntity::new_invalid(),
                    None,
                    Arc::new(super::super::quick_notes_host::HostAuthority::default()),
                    super::super::RootVisibility::new(),
                    Arc::new(super::super::RestartAdmission::default()),
                    multi_launcher::settings::NoteSettings::default(),
                    note_owner,
                    reload_error,
                    notes_wake,
                    super::JumpModeController::new(false, Default::default(), Default::default()),
                )
            });
            Self { view }
        }
    }

    impl Render for QuickNotesWakeHost {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full()
        }
    }

    struct NoopWake;

    impl std::task::Wake for NoopWake {
        fn wake(self: Arc<Self>) {}
    }

    #[test]
    fn note_reload_wakes_actual_dirty_quick_notes_and_settles_after_draft_cancel() {
        use std::future::Future as _;
        use std::task::{Context as TaskContext, Poll, Waker};

        const CHILD_ENV: &str = "ML_GPUI_NOTES_DRAFT_TEST_CHILD";
        if std::env::var_os(CHILD_ENV).as_deref() == Some(std::ffi::OsStr::new("1")) {
            let notes_dir = std::path::PathBuf::from(
                std::env::var_os("ML_NOTES_DIR").expect("disposable Notes directory"),
            );
            multi_launcher::plugins::note::refresh_cache().unwrap();
            let old_version = multi_launcher::plugins::note::note_version();
            let original = multi_launcher::plugins::note::note_cache_snapshot_with_version()
                .unwrap()
                .1
                .into_iter()
                .find(|note| note.slug == "alpha")
                .expect("initial disposable Note");
            let baseline = original.content.clone();
            let dirty_text = "# Alpha\n\nUnpublished Quick Notes draft";
            let note_owner: Arc<std::sync::Mutex<Option<Arc<NotePlugin>>>> =
                Arc::new(std::sync::Mutex::new(None));
            let reload_error = Arc::new(std::sync::Mutex::new(None));
            let notes_wake = Arc::new(HashWakeSignal::default());
            let wake_for_view = notes_wake.clone();
            let owner_for_view = note_owner.clone();
            let error_for_view = reload_error.clone();
            let mut app = gpui_test::TestAppContext::single();
            app.update(gpui_kit::init);
            let handle = app.open_window(
                size(px(480.0), px(320.0)),
                move |window, cx| {
                    QuickNotesWakeHost::new(
                        window,
                        cx,
                        owner_for_view,
                        error_for_view,
                        wake_for_view,
                    )
                },
            );
            let mut visual =
                gpui_test::VisualTestContext::from_window(handle.into(), &app);
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let view = handle
                .update(&mut app, |host, window, cx| {
                    host.view.update(cx, |view, cx| {
                    view.draft = Some(Draft {
                        original: Some(original.clone()),
                        baseline: baseline.clone(),
                    });
                    view.body.update(cx, |body, cx| {
                        body.set_value(dirty_text.to_owned(), window, cx)
                    });
                    assert!(draft_blocks(
                        false,
                        Some(&baseline),
                        view.body.read(cx).value().as_str(),
                    ));
                    });
                    host.view.clone()
                })
                .unwrap();
            visual.update(|window, cx| window.draw(cx).clear(cx));

            std::fs::write(
                notes_dir.join("alpha.md"),
                "# Alpha\n\nExternal update from another editor",
            )
            .unwrap();
            let action = super::super::search_providers::note_reload_action()
                .expect("stock Note reload action");
            let mut effects = 0;
            let work = super::super::execute_checked_note_reload(
                &action,
                || true,
                |action| {
                    effects += 1;
                    multi_launcher::launcher::launch_action(action)
                        .map_err(|error| error.to_string())
                },
                || {
                    super::super::record_note_reload_history(
                        &action,
                        "note reload",
                        multi_launcher::commands::ActivationSource::Enter,
                        10,
                    )
                },
            );
            let waker = Waker::from(Arc::new(NoopWake));
            let mut wake_context = TaskContext::from_waker(&waker);
            let mut wake_wait = Box::pin(notes_wake.wait());
            assert!(matches!(
                wake_wait.as_mut().poll(&mut wake_context),
                Poll::Pending
            ));
            let work = super::super::settle_note_reload_wake(work, &notes_wake);
            let super::super::NoteReloadWork::Succeeded(bookkeeping) = work else {
                panic!("disposable Note reload did not succeed");
            };
            assert_eq!(effects, 1);
            assert!(bookkeeping.history_error.is_none());
            assert_eq!(bookkeeping.usage_result, Ok(1));
            let history = multi_launcher::history::get_history();
            assert_eq!(history.len(), 1);
            assert_eq!(history[0].query, "note reload");
            assert_eq!(history[0].action, action);
            assert_eq!(
                multi_launcher::usage::load_usage(multi_launcher::usage::USAGE_FILE)
                    .unwrap()
                    .get("note:reload"),
                Some(&1)
            );
            assert!(matches!(
                wake_wait.as_mut().poll(&mut wake_context),
                Poll::Ready(true)
            ));
            assert_eq!(
                multi_launcher::plugins::note::note_version(),
                old_version + 1
            );

            *note_owner
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner) =
                Some(Arc::new(NotePlugin::new()));
            app.update(|cx| super::refresh_from_notes_wake(&view, cx));
            handle.update(&mut app, |host, _, cx| {
                host.view.update(cx, |view, cx| {
                    assert!(view.reload_requested);
                    assert!(!view.loading);
                    assert!(view.draft.is_some());
                    assert_eq!(view.body.read(cx).value().as_str(), dirty_text);
                    assert!(draft_blocks(
                        false,
                        Some(&baseline),
                        view.body.read(cx).value().as_str(),
                    ));
                });
            }).unwrap();

            handle.update(&mut app, |host, _, cx| {
                host.view.update(cx, |view, cx| {
                    view.draft = None;
                    view.settle_deferred_reload(cx);
                    assert!(!view.reload_requested);
                    assert!(view.loading);
                });
            }).unwrap();
            app.run_until_parked();
            handle.update(&mut app, |host, _, cx| {
                host.view.update(cx, |view, _| {
                    assert!(!view.loading);
                    assert!(view.draft.is_none());
                    assert_eq!(view.version, multi_launcher::plugins::note::note_version());
                    assert_eq!(
                        view.rows
                            .iter()
                            .find(|row| row.note.slug == "alpha")
                            .unwrap()
                            .note
                            .content,
                        "# Alpha\n\nExternal update from another editor"
                    );
                });
            }).unwrap();
            return;
        }

        let directory = tempfile::tempdir().unwrap();
        let notes_dir = directory.path().join("notes");
        let templates_dir = directory.path().join("templates");
        std::fs::create_dir_all(&notes_dir).unwrap();
        std::fs::create_dir_all(&templates_dir).unwrap();
        std::fs::write(notes_dir.join("alpha.md"), "# Alpha\n\nOriginal").unwrap();
        let child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "gpui_frontend::quick_notes::tests::note_reload_wakes_actual_dirty_quick_notes_and_settles_after_draft_cancel",
                "--nocapture",
            ])
            .current_dir(directory.path())
            .env(CHILD_ENV, "1")
            .env("ML_NOTES_DIR", &notes_dir)
            .env("ML_NOTE_TEMPLATES_DIR", &templates_dir)
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&child.stdout);
        let stderr = String::from_utf8_lossy(&child.stderr);
        assert!(
            child.status.success() && stdout.contains("1 passed"),
            "isolated Quick Notes reload test failed:\n{stdout}\n{stderr}"
        );
    }

    #[test]
    fn quick_notes_frame_reopen_raises_retained_mount_and_revokes_stale_capture() {
        use super::super::floating_workspace::{
            FloatingRect, FloatingWorkspace, FloatingWindowKey, MountIdentity,
            NoteEditorWindowId, PointerKind,
        };

        let owner = super::super::utility_mount::MountOwner::default();
        let first_receipt = owner.attach();
        let key = super::floating_workspace_key(&first_receipt);
        let first_mount = super::floating_mount_identity(&first_receipt);
        let mut workspace = FloatingWorkspace::default();
        workspace.mount(key, first_mount);
        let editor = FloatingWindowKey::NoteEditor(NoteEditorWindowId(41));
        workspace.mount(
            editor,
            MountIdentity {
                generation: 1,
                session_epoch: 1,
            },
        );
        assert!(workspace.raise(key));
        assert_eq!(workspace.focused_window(), Some(key));

        let preferred = super::super::PreferredWindowSize {
            width: 412.0,
            height: 286.0,
        };
        assert!(workspace.set_preferred_size(key, preferred));
        let capture = workspace.reserve_capture(key, first_mount, PointerKind::Move).unwrap();
        let rect = super::super::floating_workspace::FittedFloatingRect {
            requested: FloatingRect {
                x: 20.0,
                y: 20.0,
                width: preferred.width,
                height: preferred.height,
            },
            fitted: FloatingRect {
                x: 20.0,
                y: 20.0,
                width: preferred.width,
                height: preferred.height,
            },
        };
        assert!(workspace.begin_capture(capture, 24.0, 28.0, rect));
        assert!(workspace.capture_is_current(capture));
        owner.retire();
        assert!(!first_receipt.is_current());
        workspace.unmount(key);
        assert!(!workspace.capture_is_current(capture));

        let reopened_receipt = owner.attach();
        let reopened_mount = super::floating_mount_identity(&reopened_receipt);
        assert_eq!(super::floating_workspace_key(&reopened_receipt), key);
        assert_ne!(first_mount, reopened_mount);
        workspace.mount(key, reopened_mount);
        assert!(!workspace.capture_is_current(capture));
        assert!(workspace.active_capture().is_none());
        assert_eq!(workspace.focused_window(), Some(key));
        assert_eq!(
            workspace.preferred_size(key, super::FLOATING_DEFAULT_SIZE),
            preferred
        );

        let other_key = super::floating_workspace_key(
            &super::super::utility_mount::MountOwner::default().attach(),
        );
        assert_ne!(other_key, key);
    }

    #[test]
    fn save_settlement_keeps_retry_draft_but_retires_committed_draft() {
        let mut draft = Some(super::Draft {
            original: None,
            baseline: String::new(),
        });
        let (refresh, message) = super::settle_save(&mut draft, Err(anyhow::anyhow!("conflict")));
        assert!(!refresh && message.is_some() && draft.is_some());
        let note = multi_launcher::plugins::note::Note {
            title: "Title".into(),
            path: "title.md".into(),
            content: "# Title".into(),
            tags: vec![],
            links: vec![],
            slug: "title".into(),
            alias: None,
            aliases: vec![],
            entity_refs: vec![],
        };
        let (refresh, message) = super::settle_save(
            &mut draft,
            Ok(multi_launcher::plugins::note::QuickNoteWrite::Committed {
                note,
                cache_error: anyhow::anyhow!("cache"),
            }),
        );
        assert!(!refresh && message.is_some() && draft.is_none());
    }
}
