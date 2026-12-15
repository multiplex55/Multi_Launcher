//! Retained Backlinks projection and checked row actions for the Note Editor.
use super::*;
use gpui_kit::component::button::ButtonCustomVariant;
use multi_launcher::{
    notes_markdown::backlinks::{
        BacklinkRow, BacklinkTarget, PreparedBacklinkRows, backlink_rows_for_note,
    },
    plugins::todo::{CheckedTodoOwner, CheckedTodoSnapshot, TodoEntry},
};
use std::time::Instant;

const PAGE_SIZE: usize = 12;
const JUMP_SURFACE: &str = "note-backlinks";
const EDIT_DEBOUNCE: Duration = Duration::from_millis(250);
const RETRY_DELAY: Duration = Duration::from_secs(1);

pub(super) type TodoFeed = Arc<Mutex<Option<Result<Arc<CheckedTodoOwner>, String>>>>;

#[derive(Default)]
pub(super) struct PreviewTodos {
    inputs: Option<(Arc<CheckedTodoOwner>, Arc<CheckedTodoSnapshot>)>,
    pub(super) labels: HashMap<String, String>,
}

fn todo_inputs(feed: &TodoFeed) -> Option<(Arc<CheckedTodoOwner>, Arc<CheckedTodoSnapshot>)> {
    let owner = feed.lock().ok()?.as_ref()?.as_ref().ok()?.clone();
    let snapshot = owner.snapshot();
    Some((owner, snapshot))
}

impl PreviewTodos {
    pub(super) fn capture(feed: &TodoFeed) -> Arc<Self> {
        let inputs = todo_inputs(feed);
        let labels = inputs.as_ref().map_or_else(HashMap::new, |(_, snapshot)| {
            snapshot
                .entries
                .iter()
                .filter(|row| !row.id.is_empty())
                .map(|row| (row.id.clone(), row.text.clone()))
                .collect()
        });
        Arc::new(Self { inputs, labels })
    }

    pub(super) fn matches(&self, other: &Self) -> bool {
        todo_revision(&self.inputs) == todo_revision(&other.inputs)
    }

    fn can_activate(&self, feed: &TodoFeed) -> bool {
        self.inputs
            .as_ref()
            .is_some_and(|(_, snapshot)| snapshot.actionable)
            && todo_revision(&self.inputs) == todo_revision(&todo_inputs(feed))
    }
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Tab {
    #[default]
    LinkedTodos,
    RelatedNotes,
    Mentions,
}

impl Tab {
    const ALL: [(Self, &'static str, &'static str); 3] = [
        (Self::LinkedTodos, "note-backlinks-todos", "Linked Todos"),
        (Self::RelatedNotes, "note-backlinks-notes", "Related Notes"),
        (Self::Mentions, "note-backlinks-mentions", "Mentions"),
    ];

    fn rows(self, rows: &PreparedBacklinkRows) -> &[BacklinkRow] {
        match self {
            Self::LinkedTodos => &rows.linked_todos,
            Self::RelatedNotes => &rows.related_notes,
            Self::Mentions => &rows.mentions,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Control {
    Tab(Tab),
    Prev,
    Next,
}

impl Control {
    const ALL: [Self; 5] = [
        Self::Tab(Tab::LinkedTodos),
        Self::Tab(Tab::RelatedNotes),
        Self::Tab(Tab::Mentions),
        Self::Prev,
        Self::Next,
    ];

    fn index(self) -> usize {
        match self {
            Self::Tab(tab) => tab as usize,
            Self::Prev => 3,
            Self::Next => 4,
        }
    }

    fn order(self) -> u64 {
        match self {
            Self::Tab(_) => self.index() as u64,
            Self::Prev | Self::Next => (self.index() + PAGE_SIZE * 2) as u64,
        }
    }

    fn metadata(self) -> (&'static str, &'static str) {
        match self {
            Self::Tab(tab) => {
                let (_, id, label) = Tab::ALL[tab as usize];
                (id, label)
            }
            Self::Prev => ("prev", "Previous backlinks page"),
            Self::Next => ("next", "Next backlinks page"),
        }
    }

    fn destination(self, page: usize, last: usize) -> Option<usize> {
        match self {
            Self::Tab(_) => None,
            Self::Prev => page.checked_sub(1),
            Self::Next => (page < last).then(|| page + 1),
        }
    }

    fn from_target(id: &TargetId, generation: u64) -> Option<Self> {
        Self::ALL.into_iter().find(|control| {
            *id == scoped_jump::target_id(JUMP_SURFACE, generation, control.metadata().0)
        })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum RowAction {
    Title,
    Open,
}

impl RowAction {
    fn order(self, row: usize) -> u64 {
        (Tab::ALL.len() + row * 2 + self as usize) as u64
    }

    fn name(self, row: usize) -> String {
        let action = match self { Self::Title => "title", Self::Open => "open" };
        format!("row/{row}/{action}")
    }

    fn from_target(id: &TargetId, generation: u64, row: usize) -> Option<Self> {
        [Self::Title, Self::Open].into_iter().find(|action| {
            *id == scoped_jump::target_id(JUMP_SURFACE, generation, action.name(row))
        })
    }
}

struct RowControls {
    receipt: RowReceipt,
    handles: [FocusHandle; 2],
}

impl RowControls {
    fn focused(&self, window: &Window) -> bool {
        self.handles.iter().any(|handle| handle.is_focused(window))
    }
}

struct BacklinkJump {
    scope: scoped_jump::ScopedJump,
    details: details::DetailsReceipt,
    mount: utility_mount::MountReceipt,
    view_revision: u64,
}

impl BacklinkJump {
    fn matches(&self, view: &NoteEditor) -> bool {
        self.details == view.details_receipt()
            && self.view_revision == view.backlinks.view_revision
            && self.mount.matches(&view.mount)
            && self.mount.is_current()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Basis {
    source_revision: u64,
    identity: Identity,
    path: PathBuf,
    slug: String,
    title: String,
    alias: Option<String>,
    notes_directory: PathBuf,
    notes_version: u64,
    // Keep the owner alive in the request and projection alongside this key.
    todo_revision: Option<(usize, u64)>,
}

#[derive(Clone)]
struct Inputs {
    basis: Basis,
    source: SharedString,
    todos: Option<(Arc<CheckedTodoOwner>, Arc<CheckedTodoSnapshot>)>,
}

struct Request {
    inputs: Inputs,
    due: Instant,
}

struct Projection {
    inputs: Inputs,
    rows: PreparedBacklinkRows,
}

#[derive(Default)]
struct AvailableTargets {
    note: bool,
    todo: bool,
}

impl AvailableTargets {
    fn current(note: bool, todo: bool) -> Self {
        Self {
            note,
            todo: note && todo,
        }
    }

    fn allows(&self, target: &BacklinkTarget) -> bool {
        match target {
            BacklinkTarget::Note(_) => self.note,
            BacklinkTarget::Todo(_) => self.todo,
        }
    }
}

#[derive(Default)]
pub(super) struct Backlinks {
    tab: Tab,
    page: usize,
    view_revision: u64,
    request: Option<Request>,
    task: Option<Task<()>>,
    projection: Option<Projection>,
    controls: Option<[FocusHandle; 5]>,
    row_controls: Vec<RowControls>,
    jump: Option<BacklinkJump>,
}

fn maximum_page(row_count: usize) -> usize {
    row_count.div_ceil(PAGE_SIZE).saturating_sub(1)
}

impl Backlinks {
    pub(super) fn control_focused(&self, window: &Window) -> bool {
        self.controls.as_ref().is_some_and(|controls| controls.iter().any(|handle| handle.is_focused(window)))
            || self.row_controls.iter().any(|row| row.focused(window))
    }

    fn rows(&self) -> &[BacklinkRow] {
        self.projection
            .as_ref()
            .map_or(&[], |projection| self.tab.rows(&projection.rows))
    }

    fn page_rows(&self) -> &[BacklinkRow] {
        self.rows()
            .chunks(PAGE_SIZE)
            .nth(self.page)
            .unwrap_or_default()
    }

    fn has_presented_row(&self, revision: u64, row: usize, target: &BacklinkTarget) -> bool {
        revision == self.view_revision
            && self
                .page_rows()
                .get(row)
                .is_some_and(|row| &row.target == target)
    }

    fn select(&mut self, tab: Tab) {
        self.jump = None;
        self.tab = tab;
        self.page = 0;
        self.view_revision = self.view_revision.wrapping_add(1);
    }

    fn set_page(&mut self, page: usize) {
        self.jump = None;
        self.page = page.min(maximum_page(self.rows().len()));
        self.view_revision = self.view_revision.wrapping_add(1);
    }

    fn install(&mut self, projection: Projection) {
        self.projection = Some(projection);
        self.set_page(self.page);
    }

    pub(super) fn clear(&mut self) {
        self.controls = None;
        self.row_controls.clear();
        self.request = None;
        self.task = None;
        self.projection = None;
        self.set_page(0);
    }
}

#[derive(Clone)]
pub(super) struct RowReceipt {
    details: details::DetailsReceipt,
    mount: utility_mount::MountReceipt,
    view_revision: u64,
    row: usize,
    target: BacklinkTarget,
}

/// Exact Note Editor row that requested an inline Todo edit.
#[derive(Clone)]
pub(in crate::gpui_frontend) struct TodoOrigin {
    editor: WeakEntity<NoteEditor>,
    receipt: TodoSource,
    id: String,
    host: AnyWindowHandle,
    native: NativeWindow,
    focus: FocusHandle,
    popout: bool,
}

#[derive(Clone)]
enum TodoSource {
    Backlink(RowReceipt),
    Preview {
        href: String,
        occurrence: image_upload::PreviewTodoOccurrence,
        revision: u64,
        presentation: u64,
        identity: Identity,
        slug: String,
        path: PathBuf,
        mount: utility_mount::MountReceipt,
        snapshot: Arc<PreviewTodos>,
    },
}

impl TodoSource {
    fn matches(&self, view: &NoteEditor, cx: &App) -> bool {
        match self {
            Self::Backlink(receipt) => view.backlink_row_matches(receipt, cx),
            Self::Preview {
                href,
                occurrence,
                revision,
                presentation,
                identity,
                slug,
                path,
                mount,
                snapshot,
            } => {
                view.open
                    && !view.pending
                    && !view.transition_pending
                    && view.decision.is_none()
                    && !view.admission.is_fenced()
                    && view.markdown_menu.is_none()
                    && matches!(view.mode, NoteViewMode::Preview | NoteViewMode::Split)
                    && view.settings.rich_preview_enabled()
                    && view.identity == *identity
                    && view.note.slug == *slug
                    && view.note.path == *path
                    && mount.is_current()
                    && mount.matches(&view.mount)
                    && view.link_revision.load(Ordering::Acquire) == *revision
                    && view.presentation_epoch == *presentation
                    && Arc::ptr_eq(snapshot, &view.preview_todos)
                    && snapshot.can_activate(&view.backlink_todos)
                    && view.preview_ready
                    && preview_projection_current(
                        view.preview.read(cx).rendered_text().source(),
                        &view.preview_projection,
                    )
                    && view.body.read(cx).value() == view.preview_source
                    && view.preview_source_map.todo_occurrence(href) == Some(occurrence)
            }
        }
    }
}

impl TodoOrigin {
    pub(in crate::gpui_frontend) fn todo_id(&self) -> &str {
        &self.id
    }

    pub(in crate::gpui_frontend) fn host(&self) -> AnyWindowHandle {
        self.host
    }

    pub(in crate::gpui_frontend) fn native(&self) -> NativeWindow {
        self.native
    }

    pub(in crate::gpui_frontend) fn is_popout(&self) -> bool {
        self.popout
    }

    pub(in crate::gpui_frontend) fn focus(&self) -> &FocusHandle {
        &self.focus
    }

    pub(in crate::gpui_frontend) fn is_current(&self, cx: &App) -> bool {
        self.editor.upgrade().is_some_and(|editor| {
            let view = editor.read(cx);
            view.host == self.host
                && view.native == Some(self.native)
                && native_window_is_valid(self.native)
                && (view.presentation == note_editor_host::Presentation::Popout) == self.popout
                && view.host_receipt().is_none_or(|receipt| {
                    view.native_host_liveness
                        .as_ref()
                        .is_some_and(|(issued, live)| {
                            *issued == receipt && live.load(Ordering::Acquire)
                        })
                })
                && self.receipt.matches(view, cx)
        })
    }

    pub(in crate::gpui_frontend) fn source_is_foreground(
        &self,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        self.is_current(cx)
            && self.focus.is_focused(window)
            && self
                .editor
                .update(cx, |view, cx| {
                    view.current(window, cx)
                        && view.owns_focus(window, cx)
                        && !view.find_composing(window, cx)
                        && !view.aliases.composing(window, cx)
                        && !view.outline.composing(window, cx)
                })
                .unwrap_or(false)
    }

    pub(in crate::gpui_frontend) fn report(&self, message: SharedString, cx: &mut App) {
        if self.is_current(cx) {
            let _ = self.editor.update(cx, |view, cx| {
                view.message = Some(message.to_string());
                cx.notify();
            });
        }
    }
}

impl NoteEditor {
    fn backlink_todo_inputs(&self) -> Option<(Arc<CheckedTodoOwner>, Arc<CheckedTodoSnapshot>)> {
        todo_inputs(&self.backlink_todos)
    }

    pub(super) fn open_preview_todo(
        &mut self,
        href: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(occurrence) = self.preview_source_map.todo_occurrence(href).cloned() else {
            return;
        };
        let id = occurrence.id.clone();
        let receipt = TodoSource::Preview {
            href: href.to_owned(),
            occurrence,
            revision: self.link_revision.load(Ordering::Acquire),
            presentation: self.presentation_epoch,
            identity: self.identity.clone(),
            slug: self.note.slug.clone(),
            path: self.note.path.clone(),
            mount: self.mount.clone(),
            snapshot: self.preview_todos.clone(),
        };
        if receipt.matches(self, cx) {
            self.dispatch_todo_origin(id, receipt, window, cx);
        }
    }

    fn dispatch_todo_origin(
        &self,
        id: String,
        receipt: TodoSource,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(native), Some(focus)) = (self.native, window.focused(cx)) else {
            return;
        };
        let origin = TodoOrigin {
            id,
            editor: cx.weak_entity(),
            receipt,
            native,
            focus,
            host: self.host,
            popout: self.presentation == note_editor_host::Presentation::Popout,
        };
        let root = self.root.clone();
        cx.defer(move |cx| {
            let _ = root.update(cx, |root, cx| root.open_todo_from_note(origin, cx));
        });
    }

    fn backlink_basis(&self, todo_revision: Option<(usize, u64)>) -> Basis {
        Basis {
            source_revision: self.find.model.content_revision(),
            identity: self.identity.clone(),
            path: self.note.path.clone(),
            slug: self.note.slug.clone(),
            title: self.note.title.clone(),
            alias: self.note.alias.clone(),
            notes_directory: note::notes_dir(),
            notes_version: note::note_version(),
            todo_revision,
        }
    }

    pub(super) fn refresh_backlinks_after_edit(&mut self, cx: &mut Context<Self>) {
        self.request_backlinks(EDIT_DEBOUNCE, cx);
    }

    pub(super) fn refresh_backlinks(&mut self, cx: &mut Context<Self>) {
        self.request_backlinks(Duration::ZERO, cx);
    }

    fn request_backlinks(&mut self, delay: Duration, cx: &mut Context<Self>) {
        if !self.settings.backlinks_enabled || !self.open || self.admission.is_fenced() {
            self.backlinks.clear();
            return;
        }
        let todos = self.backlink_todo_inputs();
        let basis = self.backlink_basis(todo_revision(&todos));
        if self
            .backlinks
            .projection
            .as_ref()
            .is_some_and(|projection| {
                let prior = &projection.inputs.basis;
                prior.notes_directory != basis.notes_directory
                    || prior.identity != basis.identity
                    || prior.path != basis.path
                    || prior.todo_revision.map(|(owner, _)| owner)
                        != basis.todo_revision.map(|(owner, _)| owner)
            })
        {
            self.backlinks.projection = None;
            self.backlinks.set_page(0);
        }
        if self
            .backlinks
            .request
            .as_ref()
            .is_some_and(|request| request.inputs.basis == basis)
            || self
                .backlinks
                .projection
                .as_ref()
                .is_some_and(|projection| projection.inputs.basis == basis)
        {
            return;
        }
        self.backlinks.request = Some(Request {
            inputs: Inputs {
                basis,
                source: self.body.read(cx).value(),
                todos,
            },
            due: Instant::now() + delay,
        });
        self.start_backlink_request(cx);
        cx.notify();
    }

    fn start_backlink_request(&mut self, cx: &mut Context<Self>) {
        if self.backlinks.task.is_some() {
            return;
        }
        let Some(request) = &self.backlinks.request else {
            return;
        };
        let delay = request.due.saturating_duration_since(Instant::now());
        let executor = cx.background_executor().clone();
        self.backlinks.task = Some(cx.spawn(async move |weak, cx| {
            executor.timer(delay).await;
            let inputs = weak
                .update(cx, |view, cx| {
                    if let Some(request) = &view.backlinks.request
                        && request.due <= Instant::now()
                    {
                        Some(request.inputs.clone())
                    } else {
                        view.finish_backlink_task();
                        view.start_backlink_request(cx);
                        None
                    }
                })
                .ok()
                .flatten();
            let Some(inputs) = inputs else {
                return;
            };
            let result = executor.spawn(async move { project(inputs) }).await;
            let _ = weak.update(cx, |view, cx| view.settle_backlinks(result, cx));
        }));
    }

    fn finish_backlink_task(&mut self) {
        if let Some(task) = self.backlinks.task.take() {
            task.detach();
        }
    }

    fn settle_backlinks(
        &mut self,
        (inputs, rows): (Inputs, Option<PreparedBacklinkRows>),
        cx: &mut Context<Self>,
    ) {
        self.finish_backlink_task();
        if !self.settings.backlinks_enabled || !self.open || self.admission.is_fenced() {
            self.backlinks.clear();
            return;
        }
        if self
            .backlinks
            .request
            .as_ref()
            .is_some_and(|request| request.inputs.basis == inputs.basis)
        {
            let latest_todos = self.backlink_todo_inputs();
            let current = self.backlink_basis(todo_revision(&latest_todos));
            if current != inputs.basis || self.body.read(cx).value() != inputs.source {
                self.backlinks.request = None;
                self.refresh_backlinks(cx);
            } else if let Some(rows) = rows {
                self.backlinks.request = None;
                self.backlinks.install(Projection { inputs, rows });
                cx.notify();
            } else if let Some(request) = &mut self.backlinks.request {
                request.due = Instant::now() + RETRY_DELAY;
            }
        }
        self.start_backlink_request(cx);
    }

    pub(super) fn backlinks_visible(&self) -> bool {
        self.details.is_visible() && self.settings.backlinks_enabled
    }

    fn backlink_jump_available(&self, window: &Window, cx: &App) -> bool {
        self.open && self.backlinks_visible() && !self.attached_collapsed
            && !self.pending && !self.transition_pending && !self.admission.is_fenced()
            && self.decision.is_none() && self.markdown_menu.is_none()
            && self.host.window_id() == window.window_handle().window_id()
            && window.is_window_active() && !window.has_active_prompt()
            && self.focus.contains_focused(window, cx)
    }

    pub(super) fn sync_backlink_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.backlinks_visible() {
            self.backlinks.jump = None;
            self.backlinks.controls = None;
            self.backlinks.row_controls.clear();
            return;
        }
        // A projection or page change replaces the hint map, but the same
        // focused tab must stay keyboard-operable across that replacement.
        self.backlinks.controls.get_or_insert_with(|| {
            std::array::from_fn(|_| cx.focus_handle().tab_stop(true))
        });
        let details = self.details_receipt();
        let view_revision = self.backlinks.view_revision;
        let rows = self.backlinks.page_rows();
        // A slot on another page may point to a different destination. Never
        // move keyboard activation to that replacement by reusing its handle.
        if rows.len() != self.backlinks.row_controls.len()
            || self.backlinks.row_controls.first().is_some_and(|first| {
                first.receipt.details != details || first.receipt.view_revision != view_revision
                    || !first.receipt.mount.matches(&self.mount)
            })
        {
            if self.backlinks.row_controls.iter().any(|row| row.focused(window)) {
                self.details_focus.focus(window, cx);
            }
            self.backlinks.row_controls = rows.iter().enumerate().map(|(row, entry)| RowControls {
                receipt: RowReceipt {
                    details, mount: self.mount.clone(), view_revision, row, target: entry.target.clone(),
                },
                handles: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
            }).collect();
        }
        if !self.backlink_jump_available(window, cx) || window.has_active_dialog(cx) {
            self.backlinks.jump = None;
            return;
        }
        if self.backlinks.jump.as_ref().is_some_and(|jump| jump.matches(self)) {
            return;
        }
        let Some(root) = self.root.upgrade() else { return };
        self.backlinks.jump = Some(BacklinkJump {
            scope: scoped_jump::ScopedJump::new(JUMP_SURFACE, root.read(cx).search_jump_mode.fresh()),
            details: self.details_receipt(),
            mount: self.mount.clone(),
            view_revision: self.backlinks.view_revision,
        });
    }

    pub(in crate::gpui_frontend) fn handle_backlink_jump(
        &mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let Some(issued) = &self.backlinks.jump else { return false };
        if !issued.scope.controller.should_process_key_down(receipt)
            || !issued.matches(self) || !self.backlink_jump_available(window, cx)
            || !self.details_link_source_current(issued.details, &issued.mount, window, cx)
            || !scoped_jump::host_matches(
                self.native, self.host.window_id() == window.window_handle().window_id(),
                self.presentation == note_editor_host::Presentation::Popout
                    || (self.visibility.active.load(Ordering::Acquire) && self.visibility.visible.load(Ordering::Acquire)),
                window.is_window_active(), receipt,
            )
        {
            return false;
        }
        let Some(jump) = &mut self.backlinks.jump else { return false };
        let scope = &mut jump.scope;
        let frame = scope.frame.borrow();
        let retired = scope.controller.reconcile_frame(frame.as_ref());
        if !scope.controller.owns_key(receipt.virtual_key)
            && frame.as_ref().is_none_or(|frame| frame.targets.is_empty())
        {
            if retired { cx.notify(); }
            return false;
        }
        let outcome = scope.controller.process_key_down(receipt, frame.as_ref(), scope.generation);
        let generation = scope.generation;
        let selected = outcome.selected_target.filter(|id| frame.as_ref().is_some_and(|frame| frame.has_target(id)));
        drop(frame);
        if let Some(id) = selected {
            if let Some(control) = Control::from_target(&id, generation)
                && let Some(handles) = &self.backlinks.controls
            {
                handles[control.index()].focus(window, cx);
            } else if let Some((row, action)) = self.backlinks.row_controls.iter().find_map(|row| {
                RowAction::from_target(&id, generation, row.receipt.row).map(|action| (row, action))
            }) && self.backlink_row_matches(&row.receipt, cx) {
                row.handles[action as usize].focus(window, cx);
            }
        }
        if retired || outcome.repaint { cx.notify(); }
        outcome.consumed
    }

    fn available_backlink_targets(&self, cx: &App) -> AvailableTargets {
        let Some(projection) = &self.backlinks.projection else {
            return AvailableTargets::default();
        };
        let basis = &projection.inputs.basis;
        // A Todo-only revision does not supersede the visible Note links.
        let note = self.backlink_basis(basis.todo_revision) == *basis
            && self.body.read(cx).value() == projection.inputs.source;
        let todos = self.backlink_todo_inputs();
        AvailableTargets::current(
            note,
            todo_revision(&todos) == basis.todo_revision
                && todos.is_some_and(|(_, snapshot)| snapshot.actionable),
        )
    }

    fn backlink_row_matches(&self, receipt: &RowReceipt, cx: &App) -> bool {
        self.open
            && !self.pending
            && !self.transition_pending
            && !self.admission.is_fenced()
            && self.decision.is_none()
            && self.markdown_menu.is_none()
            && self.backlinks_visible()
            && receipt.details == self.details_receipt()
            && receipt.mount.is_current()
            && receipt.mount.matches(&self.mount)
            && self
                .backlinks
                .has_presented_row(receipt.view_revision, receipt.row, &receipt.target)
            && self.available_backlink_targets(cx).allows(&receipt.target)
    }

    pub(super) fn backlink_row_current(
        &self,
        receipt: &RowReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.backlink_row_matches(receipt, cx)
            && self.details_link_source_current(receipt.details, &receipt.mount, window, cx)
    }

    fn open_backlink(&mut self, receipt: RowReceipt, window: &mut Window, cx: &mut Context<Self>) {
        if !self.backlink_row_current(&receipt, window, cx)
            || self.pending
            || self.decision.is_some()
            || self.find_composing(window, cx)
        {
            return;
        }
        match &receipt.target {
            BacklinkTarget::Note(slug) => {
                let source_slug = self.note.slug.clone();
                let source_path = self.note.path.clone();
                let mount = receipt.mount.clone();
                self.open_checked_note_link(
                    NoteLinkTarget::ExactSlug(slug.clone()),
                    NoteLinkOrigin::Backlink(receipt),
                    self.presentation_epoch,
                    &source_slug,
                    &source_path,
                    &mount,
                    window,
                    cx,
                );
            }
            BacklinkTarget::Todo(id) => {
                self.dispatch_todo_origin(id.clone(), TodoSource::Backlink(receipt), window, cx);
            }
        }
    }

    #[inline(never)]
    pub(super) fn render_backlinks(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.backlinks_visible() {
            return None;
        }
        let details = self.details_receipt();
        let mount = self.mount.clone();
        let view_revision = self.backlinks.view_revision;
        let jump = self.backlinks.jump.as_ref();
        let draft = jump.and_then(|jump| jump.scope.begin());
        let publisher = jump.zip(draft.clone()).map(|(jump, draft)| {
            let generation = jump.scope.generation;
            jump.scope.publish(draft, cx, move |view, frame, window, cx, changed| {
                let current = view.backlink_jump_available(window, cx)
                    && view.backlinks.jump.as_ref().is_some_and(|issued| issued.matches(view));
                let Some(jump) = &mut view.backlinks.jump else { return };
                if jump.scope.generation != generation { return; }
                let controller = &mut jump.scope.controller;
                let repaint = if !current {
                    controller.retire()
                } else {
                    controller.reconcile_frame(Some(frame))
                        || (changed && controller.is_active() && frame.matches_active_session)
                };
                if repaint { cx.notify(); }
            })
        });
        let wrap = |mut button: Button, control: Control, enabled: bool| {
            if let Some(handles) = &self.backlinks.controls {
                button = button.track_focus(&handles[control.index()]);
            }
            if enabled && let Some(jump) = jump {
                let (name, label) = control.metadata();
                jump.scope.wrap_button_above(button, name, label, control.order(), draft.clone(), cx)
            } else {
                button.into_any_element()
            }
        };
        let palette = appearance::current(cx).palette;
        let border = appearance::to_hsla(palette.control_border);
        let tab_style = ButtonCustomVariant::new(cx)
            .foreground(appearance::to_hsla(palette.primary_text))
            .hover(appearance::to_hsla(palette.control_hover_fill))
            .active(appearance::to_hsla(palette.selection_fill));
        let mut tabs = div().flex().flex_wrap().gap_1();
        for (tab, id, label) in Tab::ALL {
            let mount = mount.clone();
            tabs = tabs.child(wrap(
                Button::new(id)
                    .label(label)
                    .custom(tab_style)
                    .selected(self.backlinks.tab == tab)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.backlinks_visible()
                            && view.details_link_source_current(details, &mount, window, cx)
                        {
                            view.backlinks.select(tab);
                            cx.notify();
                        }
                    })),
                Control::Tab(tab), true,
            ));
        }
        let mut section = div()
            .id("note-backlinks")
            .flex()
            .flex_col()
            .gap_1()
            .border_t_1()
            .border_b_1()
            .border_color(border)
            .py_1()
            .child(Label::new("Backlinks"))
            .child(tabs);
        let presented = self.backlinks.page_rows();
        if presented.is_empty() {
            return Some(
                section
                    .child(div().text_xs().child("No backlinks in this category."))
                    .children(publisher)
                    .into_any_element(),
            );
        }
        let targets = self.available_backlink_targets(cx);
        for (index, (row, controls)) in presented.iter().zip(&self.backlinks.row_controls).enumerate() {
            let disabled = !targets.allows(&row.target);
            let row_button = |button: Button, action: RowAction| {
                let receipt = controls.receipt.clone();
                let button = button.track_focus(&controls.handles[action as usize])
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.open_backlink(receipt.clone(), window, cx)
                    }));
                if !disabled && let Some(jump) = jump {
                    let label = match action {
                        RowAction::Title => format!("Backlink {}", row.title),
                        RowAction::Open => format!("Open backlink {}", row.title),
                    };
                    jump.scope.wrap_button_above(
                        button, &action.name(index), &label, action.order(index), draft.clone(), cx,
                    )
                } else {
                    button.into_any_element()
                }
            };
            section = section.child(
                div()
                    .id(SharedString::from(format!(
                        "note-backlink-row-{index}-{:?}",
                        row.target
                    )))
                    .flex()
                    .flex_col()
                    .items_start()
                    .gap_2()
                    .border_b_1()
                    .border_color(border)
                    .pb_1()
                    .child(row_button(
                        Button::new("note-backlink-title")
                            .label(row.title.clone())
                            .ghost(),
                        RowAction::Title,
                    ))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .gap_1()
                            .text_xs()
                            .child(format!("[{}]", row.type_badge))
                            .child(format!("updated {}", row.updated))
                            .child(format!("reason: {}", row.reason)),
                    )
                    .child(div().text_xs().child(row.snippet.clone()))
                    .child(row_button(Button::new("note-backlink-open").label("Open"), RowAction::Open)),
            );
        }
        let page = self.backlinks.page;
        let last = maximum_page(self.backlinks.rows().len());
        if last > 0 {
            let mut controls = div().flex().items_center().gap_1();
            for (id, label, control) in [
                ("note-backlinks-prev", "Prev", Control::Prev),
                ("note-backlinks-next", "Next", Control::Next),
            ] {
                let target = control.destination(page, last);
                let mount = mount.clone();
                controls = controls.child(wrap(
                    Button::new(id)
                        .label(label)
                        .small()
                        .disabled(target.is_none())
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if let Some(target) = target
                                && view.backlinks_visible()
                                && view.backlinks.view_revision == view_revision
                                && view.details_link_source_current(details, &mount, window, cx)
                            {
                                view.backlinks.set_page(target);
                                cx.notify();
                            }
                        })),
                    control, target.is_some(),
                ));
                if control == Control::Prev {
                    controls = controls.child(div().text_xs().child(format!(
                        "Page {}/{}",
                        page + 1,
                        last + 1
                    )));
                }
            }
            section = section.child(controls);
        }
        Some(section.children(publisher).into_any_element())
    }
}

fn todo_revision(
    todos: &Option<(Arc<CheckedTodoOwner>, Arc<CheckedTodoSnapshot>)>,
) -> Option<(usize, u64)> {
    todos
        .as_ref()
        .map(|(owner, snapshot)| (Arc::as_ptr(owner) as usize, snapshot.generation))
}

fn project(inputs: Inputs) -> (Inputs, Option<PreparedBacklinkRows>) {
    let rows = (|| {
        let (version, notes) = note::note_cache_snapshot_with_version().ok()?;
        if version != inputs.basis.notes_version {
            return None;
        }
        // A nonactionable snapshot still carries its last valid Todo rows.
        let todos = inputs
            .todos
            .as_ref()
            .map(|(_, snapshot)| snapshot.entries.as_ref());
        Some(project_rows(&inputs, todos, &notes))
    })();
    (inputs, rows)
}

fn project_rows(
    inputs: &Inputs,
    todos: Option<&[TodoEntry]>,
    notes: &[Note],
) -> PreparedBacklinkRows {
    let note = Note {
        title: inputs.basis.title.clone(),
        path: inputs.basis.path.clone(),
        slug: inputs.basis.slug.clone(),
        alias: inputs.basis.alias.clone(),
        content: inputs.source.to_string(),
        entity_refs: note::extract_entity_refs(&inputs.source),
        tags: Vec::new(),
        links: Vec::new(),
        aliases: Vec::new(),
    };
    backlink_rows_for_note(&note, todos.unwrap_or_default(), notes)
}

#[cfg(test)]
mod tests {
    use super::{
        AvailableTargets, BacklinkRow, BacklinkTarget, Backlinks, Basis, Identity, Inputs, Note,
        PreparedBacklinkRows, Projection, Tab, TodoEntry, project_rows,
    };

    fn fixture(slug: &str, source_revision: u64, todos: usize) -> Projection {
        let linked_todos = (0..todos)
            .map(|id| BacklinkRow {
                title: format!("Todo {id}"),
                type_badge: "Todo".into(),
                updated: "n/a".into(),
                snippet: String::new(),
                reason: "note mentions todo".into(),
                target: BacklinkTarget::Todo(id.to_string()),
            })
            .collect();
        Projection {
            inputs: Inputs {
                basis: Basis {
                    source_revision,
                    identity: Identity::Existing(slug.into()),
                    path: format!("{slug}.md").into(),
                    slug: slug.into(),
                    title: "Current note".into(),
                    alias: None,
                    notes_directory: "notes".into(),
                    notes_version: 1,
                    todo_revision: Some((1, 1)),
                },
                source: "".into(),
                todos: None,
            },
            rows: PreparedBacklinkRows {
                linked_todos,
                related_notes: Vec::new(),
                mentions: Vec::new(),
            },
        }
    }

    #[test]
    fn note_backlinks_keep_note_links_and_show_last_good_todos_when_todo_store_is_unavailable() {
        let mut projection = fixture("note", 0, 0);
        projection.inputs.source = "@todo:retained".into();
        let notes = [Note {
            title: "Related".into(),
            path: "related.md".into(),
            slug: "related".into(),
            content: "[[note]]".into(),
            links: vec!["note".into()],
            alias: None,
            aliases: Vec::new(),
            tags: Vec::new(),
            entity_refs: Vec::new(),
        }];
        let last_good = [TodoEntry {
            id: "retained".into(),
            text: "Last good".into(),
            done: false,
            priority: 0,
            tags: Vec::new(),
            entity_refs: Vec::new(),
        }];

        let note_target = BacklinkTarget::Note("related".into());
        let without_todos = project_rows(&projection.inputs, None, &notes);
        assert_eq!(without_todos.related_notes[0].target, note_target);
        assert!(without_todos.linked_todos.is_empty());

        let with_last_good = project_rows(&projection.inputs, Some(&last_good), &notes);
        let todo_target = BacklinkTarget::Todo("retained".into());
        assert_eq!(with_last_good.related_notes[0].target, note_target);
        assert_eq!(with_last_good.linked_todos[0].target, todo_target);
        let unavailable = AvailableTargets::current(true, false);
        assert!(unavailable.allows(&note_target));
        assert!(!unavailable.allows(&todo_target));
        assert!(AvailableTargets::current(true, true).allows(&todo_target));
        assert!(!AvailableTargets::current(false, true).allows(&todo_target));
    }

    #[test]
    fn note_backlinks_jump_orders_visible_controls_and_excludes_disabled_paging() {
        use super::{Control, JUMP_SURFACE, TargetKind, TargetMetadata, scoped_jump};
        use multi_launcher::launcher::jump_mode::HintMap;

        let generation = 41;
        for (page, last, paging) in [
            (0, 0, vec![]),
            (0, 2, vec![Control::Next]),
            (1, 2, vec![Control::Prev, Control::Next]),
            (2, 2, vec![Control::Prev]),
        ] {
            let map = HintMap::assign(Control::ALL.into_iter().rev().filter_map(|control| {
                if !matches!(control, Control::Tab(_)) && control.destination(page, last).is_none() {
                    return None;
                }
                let (name, label) = control.metadata();
                let id = scoped_jump::target_id(JUMP_SURFACE, generation, name);
                Some(TargetMetadata::new(id, label, TargetKind::Button, control.order()))
            })).unwrap();
            let actual = map.assignments().iter().map(|assignment| {
                let id = assignment.target().id();
                assert_eq!(Control::from_target(id, generation + 1), None);
                Control::from_target(id, generation).unwrap()
            }).collect::<Vec<_>>();
            let mut expected = vec![
                Control::Tab(Tab::LinkedTodos),
                Control::Tab(Tab::RelatedNotes),
                Control::Tab(Tab::Mentions),
            ];
            expected.extend(paging);
            assert_eq!(actual, expected);
        }
    }

    #[test]
    fn note_backlinks_jump_distinguishes_repeated_row_actions_and_rejects_old_pages() {
        use super::{Control, JUMP_SURFACE, PAGE_SIZE, RowAction, scoped_jump};

        let mut projection = fixture("note", 0, PAGE_SIZE + 1);
        let repeated = BacklinkTarget::Todo("0".into());
        projection.rows.linked_todos[1].target = repeated.clone();
        projection.rows.linked_todos[PAGE_SIZE].target = repeated.clone();
        let mut backlinks = Backlinks::default();
        backlinks.install(projection);
        let revision = backlinks.view_revision;
        let generation = 52;
        assert!(Control::Tab(Tab::Mentions).order() < RowAction::Title.order(0));
        assert!(RowAction::Open.order(PAGE_SIZE - 1) < Control::Prev.order());
        for index in 0..2 {
            assert!(backlinks.has_presented_row(revision, index, &repeated));
            assert!(RowAction::Title.order(index) < RowAction::Open.order(index));
            assert!(RowAction::Open.order(index) < RowAction::Title.order(index + 1));
            for action in [RowAction::Title, RowAction::Open] {
                let id = scoped_jump::target_id(JUMP_SURFACE, generation, action.name(index));
                assert_eq!(RowAction::from_target(&id, generation, index), Some(action));
                assert_eq!(RowAction::from_target(&id, generation, 1 - index), None);
                assert_eq!(RowAction::from_target(&id, generation + 1, index), None);
            }
        }
        backlinks.set_page(1);
        assert!(backlinks.has_presented_row(backlinks.view_revision, 0, &repeated));
        assert!(!backlinks.has_presented_row(revision, 0, &repeated));
    }

    #[test]
    fn note_backlinks_page_actions_require_the_exact_painted_target_and_reset_on_tab_selection() {
        let mut backlinks = Backlinks::default();
        assert_eq!(backlinks.tab, Tab::LinkedTodos);
        backlinks.install(fixture("note", 0, 13));
        assert_eq!(backlinks.page_rows().len(), 12);
        let first = backlinks.view_revision;
        let first_target = BacklinkTarget::Todo("0".into());
        assert!(backlinks.has_presented_row(first, 0, &first_target));
        assert!(!backlinks.has_presented_row(first, 0, &BacklinkTarget::Note("0".into())));
        backlinks.set_page(1);
        assert_eq!(backlinks.page_rows().len(), 1);
        assert!(!backlinks.has_presented_row(first, 0, &first_target));
        backlinks.select(Tab::LinkedTodos);
        assert_eq!(backlinks.page, 0);
        backlinks.select(Tab::RelatedNotes);
        assert!(backlinks.page_rows().is_empty());
    }

    #[test]
    fn note_backlinks_refresh_clamps_page_and_revokes_previous_projection() {
        let mut backlinks = Backlinks::default();
        backlinks.install(fixture("note", 0, 25));
        backlinks.set_page(2);
        let previous = backlinks.view_revision;
        let previous_target = BacklinkTarget::Todo("24".into());
        assert!(backlinks.has_presented_row(previous, 0, &previous_target));
        backlinks.install(fixture("note", 1, 7));
        assert_eq!(backlinks.page, 0);
        assert_eq!(backlinks.page_rows().len(), 7);
        assert!(!backlinks.has_presented_row(previous, 0, &previous_target));
        backlinks.clear();
        assert!(backlinks.page_rows().is_empty());
    }
}
