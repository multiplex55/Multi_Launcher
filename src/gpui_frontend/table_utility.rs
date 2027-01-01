//! Retained Table Utility and CSV Viewer. The session owns all accepted data and jobs.
use super::*;
use gpui_kit::base::InteractiveElementExt as _;
use gpui_kit::Focusable as _;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::SelectItem;
use multi_launcher::table_utility::{
    DelimiterChoice, EffectiveSortMode, RowWidthPolicy, TableDelimiter, TableDocumentId,
    TableFileParseOptions, TableJsonShape, TableResourceError, TableResourcePolicy, TableRowId, TableSort,
    TableSortDirection, TableUtilityProfile, TableViewId, TableWarning, bounded_cell_preview,
    TableFileProjectedPage, TableFileRowId, TableObjectShapeAvailability, TableResourceOwned, TableSourceId,
    TABLE_FILE_PAGE_MAX_ROWS,
};
use multi_launcher::table_utility_session::{
    TableExportKind, TableExportOperation, TableExportPayload, TableParseState,
    TableProjectionState, TableSelectionRevision, TableSessionLifetime, TableSessionSnapshot,
    TableSourceRevision, TableUtilitySession, TableViewRevision,
};

use super::floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use super::utility_mount::{MountOwner, MountReceipt};
use super::{utility_host, utility_mount};
use multi_launcher::clipboard_modify::clipboard::{
    ArboardClipboardBackend, ClipboardBackend, ClipboardError,
};
use multi_launcher::commands::TableUtilityCommand;
use multi_launcher::plugin::Plugin;
use multi_launcher::plugins::{csv::CsvPlugin, table_utility::TableUtilityPlugin};

pub(super) struct TableUtilityView {
    jump: super::table_jump::TableJump,
    root: WeakEntity<RootWindow>,
    owner: MountOwner,
    native: Option<NativeWindow>,
    popout: bool,
    rehosting: bool,
    transfer_source: Option<(WindowId, hash_dock::Gesture, bool)>,
    focus: FocusHandle,
    overwrite_cancel_focus: FocusHandle,
    save_json_focus: FocusHandle,
    overwrite_focus_request: Option<OverwriteFocus>,
    pub(super) resize_focus: FocusHandle,
    _jump_observers: Option<(Subscription, Subscription, Subscription)>,
    admission: Arc<RestartAdmission>,
    session: TableUtilitySession,
    wake: Arc<HashWakeSignal>,
    profile: TableUtilityProfile,
    editors: Option<Editors>,
    diagnostics: bool,
    clipboard: Arc<dyn ClipboardBackend>,
    pending_copy: Option<(TableExportOperation, Basis)>,
    picker: Option<(u64, Basis)>,
    pending_save: Option<(TableExportOperation, Basis, std::path::PathBuf)>,
    pending_overwrite: Option<(Basis, std::path::PathBuf, multi_launcher::table_utility_session::TableExportReceipt)>,
    saving: bool,
    next_picker: u64,
    active_picker: Option<u64>,
    file_history: Vec<u64>,
    file_history_basis: Option<(TableSourceRevision, TableViewRevision)>,
    file_grid_scroll: ScrollHandle,
    file_columns_scroll: ScrollHandle,
    file_grid_source: Option<TableSourceId>,
    pending_file_navigation: Option<(FilePageMove, u64, u64)>,
    include_headers: bool,
    json_shape: TableJsonShape,
}

struct Editors {
    receipt: MountReceipt,
    host: WindowId,
    display_revision: u64,
    source: Entity<TextareaState>,
    filter: Entity<InputState>,
    delimiter: Entity<SelectState<Vec<Setting>>>,
    width: Option<Entity<SelectState<Vec<Setting>>>>,
    _subscriptions: Vec<Subscription>,
}

const SOURCE_PREVIEW_CHARS: usize = 2_048;
const FILE_ROW_HEADER_WIDTH: f32 = 116.;
const FILE_COLUMN_WIDTH: f32 = 180.;
const FILE_COLUMN_WINDOW_LIMIT: f32 = 64.;
const FILE_SCHEMA_ROW_HEIGHT: f32 = 28.;
const FILE_SCHEMA_VIEWPORT: f32 = 128.;

fn file_column_label(headers: Option<&[Option<String>]>, column: usize) -> String {
    headers.and_then(|headers| headers.get(column)).and_then(Option::as_deref)
        .filter(|header| !header.is_empty())
        .map(|header| bounded_cell_preview(header, 64))
        .unwrap_or_else(|| format!("Column {}", column + 1))
}

fn file_column_window(columns: usize, offset: f32, viewport: f32) -> std::ops::Range<usize> {
    if columns == 0 { return 0..0; }
    // Include one column on each side of the viewport to keep scrolling continuous.
    let viewport = if viewport.is_finite() {
        viewport.clamp(1., FILE_COLUMN_WIDTH * FILE_COLUMN_WINDOW_LIMIT)
    } else { 1. };
    let max_offset = (FILE_ROW_HEADER_WIDTH + columns as f32 * FILE_COLUMN_WIDTH - viewport).max(0.);
    let offset = if offset.is_finite() { offset.clamp(0., max_offset) } else { 0. };
    let first = ((offset - FILE_ROW_HEADER_WIDTH) / FILE_COLUMN_WIDTH).floor().max(0.) as usize;
    let end = ((offset + viewport - FILE_ROW_HEADER_WIDTH) / FILE_COLUMN_WIDTH).ceil().max(0.) as usize;
    let start = first.saturating_sub(1).min(columns);
    start..end.saturating_add(1).min(columns).max(start)
}

fn file_grid_offset(columns: usize, offset: f32, viewport: f32) -> f32 {
    if !offset.is_finite() || !viewport.is_finite() || viewport <= 0. { return 0.; }
    let maximum = (FILE_ROW_HEADER_WIDTH + columns as f32 * FILE_COLUMN_WIDTH - viewport).max(0.);
    offset.clamp(0., maximum)
}

fn file_schema_window(columns: usize, offset: f32) -> std::ops::Range<usize> {
    if columns == 0 { return 0..0; }
    let maximum = (columns as f32 * FILE_SCHEMA_ROW_HEIGHT - FILE_SCHEMA_VIEWPORT).max(0.);
    let offset = if offset.is_finite() { offset.clamp(0., maximum) } else { 0. };
    let first = (offset / FILE_SCHEMA_ROW_HEIGHT).floor() as usize;
    let end = ((offset + FILE_SCHEMA_VIEWPORT) / FILE_SCHEMA_ROW_HEIGHT).ceil() as usize;
    first.saturating_sub(1)..end.saturating_add(1).min(columns)
}

fn file_schema_space(rows: usize) -> Div {
    div().h(px(rows as f32 * FILE_SCHEMA_ROW_HEIGHT)).flex_shrink_0()
}

fn file_column_space(columns: usize) -> Div {
    div().w(px(columns as f32 * FILE_COLUMN_WIDTH)).flex_shrink_0()
}

fn file_grid_cell(text: String) -> Div {
    div().w(px(FILE_COLUMN_WIDTH)).flex_shrink_0().px_1().overflow_hidden()
        .child(div().w_full().truncate().child(text))
}

#[derive(Clone, Copy, Default)]
struct TransferBlockers {
    rehosting: bool,
    picking: bool,
    copying: bool,
    saving: bool,
    overwrite: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CloseKeyIntent { CancelOverwrite, Close, Blocked }

#[derive(Clone, Copy, PartialEq, Eq)]
enum OverwriteFocus { Confirm(TableExportOperation), Return }

impl TransferBlockers {
    fn any(self) -> bool {
        self.rehosting || self.picking || self.copying || self.saving || self.overwrite
    }

    fn allows(self, mounted: bool, fenced: bool, composing: bool) -> bool {
        mounted && !fenced && !composing && !self.any()
    }

    fn close_key_intent(self) -> CloseKeyIntent {
        if self.rehosting || self.picking || self.copying || self.saving {
            CloseKeyIntent::Blocked
        } else if self.overwrite {
            CloseKeyIntent::CancelOverwrite
        } else {
            CloseKeyIntent::Close
        }
    }
}

fn table_close_key(key: &str, modifiers: Modifiers) -> bool {
    (key == "escape" && modifiers == Modifiers::default())
        || (key == "w" && modifiers == (Modifiers { control: true, ..Modifiers::default() }))
}

fn table_close_key_is_initial(held: bool, escape: bool, escape_latched: bool) -> bool {
    !held && (!escape || !escape_latched)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Setting {
    Delimiter(DelimiterChoice),
    Width(RowWidthPolicy),
}
impl SelectItem for Setting {
    type Value = Self;
    fn value(&self) -> &Self {
        self
    }
    fn title(&self) -> SharedString {
        match self {
            Self::Delimiter(DelimiterChoice::Auto) => "Auto delimiter",
            Self::Delimiter(DelimiterChoice::Explicit(TableDelimiter::Comma)) => "CSV comma",
            Self::Delimiter(DelimiterChoice::Explicit(TableDelimiter::Tab)) => "TSV tab",
            Self::Width(RowWidthPolicy::Lenient) => "Lenient row widths",
            Self::Width(RowWidthPolicy::Strict) => "Strict row widths",
        }
        .into()
    }
}

fn switch_profile(session: &mut TableUtilitySession, profile: TableUtilityProfile) {
    session.set_parse_options(profile.initial_parse_options());
    if let Some(sort) = session.view_options().sort {
        session.set_sort(Some(TableSort {
            mode: profile.sort_mode(),
            ..sort
        }));
    }
}

// Virtual rows keep a copyable key and validate it against the live mount.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Presentation {
    owner: u64,
    generation: u64,
}

impl Presentation {
    fn capture(receipt: &MountReceipt) -> Self {
        Self {
            owner: receipt.owner_identity(),
            generation: receipt.generation(),
        }
    }

    fn current(self, receipt: &MountReceipt) -> bool {
        receipt.is_current() && self == Self::capture(receipt)
    }
}

// A parse can replace a document without changing the draft or filter.
// Include both accepted identities as well as the requested revisions.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Basis {
    presentation: Presentation,
    lifetime: TableSessionLifetime,
    source: TableSourceRevision,
    view: TableViewRevision,
    selection: TableSelectionRevision,
    document: Option<TableDocumentId>,
    projection: Option<TableViewId>,
}
impl Basis {
    pub(super) fn capture(s: &TableSessionSnapshot, receipt: &MountReceipt) -> Self {
        Self {
            presentation: Presentation::capture(receipt),
            lifetime: s.lifetime,
            source: s.source_revision,
            view: s.view_revision,
            selection: s.selection_revision,
            document: s.document.as_ref().map(|doc| doc.id()),
            projection: s.projection.as_ref().map(|view| view.id()),
        }
    }
}

#[derive(Clone)]
pub(super) enum Action {
    Header(bool),
    Parse,
    Diagnostics,
    Sort(usize),
    Column(usize, bool),
    Row(TableRowId, bool),
    FilePage(FilePageMove),
    FileRow(FilePageIdentity, TableFileRowId, bool),
    Paste,
    OpenFile(bool),
    SaveJson,
    ConfirmOverwrite(TableExportOperation, bool),
    Copy(TableExportKind),
    CopyPreviousCsv,
    Headers(bool),
    JsonShape(TableJsonShape),
}

pub(super) fn main_action_allowed(pending: Option<(Basis, TableExportOperation)>, basis: Basis, action: &Action) -> bool {
    match action {
        Action::ConfirmOverwrite(operation, _) => pending == Some((basis, *operation)),
        _ => pending.is_none(),
    }
}

#[derive(Clone)]
pub(super) struct FilePageIdentity(TableResourceOwned<TableFileProjectedPage>);

impl FilePageIdentity {
    fn current(&self, snapshot: &TableSessionSnapshot, row: TableFileRowId) -> bool {
        !snapshot.file_page_pending
            && snapshot.file_page.as_ref().is_some_and(|page| {
                self.0.ptr_eq(page)
                    && snapshot.accepted_source.as_ref().and_then(|source| source.file_source())
                        .is_some_and(|source| source.id() == page.source_id())
                    && page.source_id() == row.source()
                    && page.rows().iter().any(|entry| entry.id() == row)
            })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum FilePageMove {
    First,
    Previous,
    Next,
    Last,
}

impl TableUtilityView {
    pub(super) fn profile(&self) -> TableUtilityProfile { self.profile }
    fn busy(&self) -> bool {
        self.transfer_blockers().any()
    }

    fn transfer_blockers(&self) -> TransferBlockers {
        TransferBlockers {
            rehosting: self.rehosting,
            picking: self.active_picker.is_some() || self.picker.is_some(),
            copying: self.pending_copy.is_some(),
            saving: self.pending_save.is_some() || self.saving,
            overwrite: self.pending_overwrite.is_some(),
        }
    }

    fn composing(&self, cx: &App) -> bool {
        self.editors.as_ref().is_some_and(|e| {
            e.source.read(cx).has_active_composition() || e.filter.read(cx).has_active_composition()
        })
    }

    fn flush_editors(&mut self, cx: &App) -> Result<(), String> {
        let Some(e) = &self.editors else { return Err("Table Utility is closed.".into()); };
        if self.session.snapshot().source_is_editable() {
            let source = e.source.read(cx).value().to_string();
            if source != self.session.source() { self.session.inline_source_changed(source)?; }
        }
        let filter = e.filter.read(cx).value().to_string();
        if filter != self.session.view_options().filter { self.session.set_filter(filter); }
        Ok(())
    }

    pub(super) fn rehost_ready(&self) -> bool {
        self.transfer_blockers().allows(
            self.editors.as_ref().is_some_and(|e| e.receipt.is_current()),
            self.admission.is_fenced(), false)
    }

    fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = &self.editors else { return; };
        if !self.rehost_ready() || self.composing(cx) || !self.current(Presentation::capture(&e.receipt), window, cx) { return; }
        let receipt = e.receipt.clone();
        if let Err(error) = self.flush_editors(cx) {
            self.session.set_message(error);
            cx.notify();
            return;
        }
        let Some(root) = self.root.upgrade() else { return; };
        let Some(source) = self.native.filter(|native| native_window_is_valid(*native)
            && current_foreground_identity() == Some(native.identity)) else { return; };
        let gesture = hash_dock::Gesture { source, foreground_authorized: true,
            visibility_revision: root.read(cx).root_visibility.request_revision.load(Ordering::Acquire) };
        let target = !self.popout;
        let host = window.window_handle().window_id();
        self.rehosting = true;
        self.transfer_source = Some((host, gesture, self.popout));
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| root.start_hosted_rehost::<TableUtilityView>(target, Some(gesture), receipt, None, None, cx));
        }).detach();
        cx.notify();
    }

    fn replace_host(&mut self, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        self.return_jump_keys(cx);
        self._jump_observers = None;
        let receipt = self.owner.attach();
        self.editors = Some(self.make_editors(receipt.clone(), window, cx));
        self.native = native;
        self.focus = cx.focus_handle();
        self.overwrite_cancel_focus = cx.focus_handle();
        self.save_json_focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        self._jump_observers = Some(self.observe_jump(receipt, window, cx));
        cx.notify();
    }

    fn change_profile(&mut self, profile: TableUtilityProfile, window: &mut Window, cx: &mut Context<Self>) {
        if profile == self.profile || !self.rehost_ready() || self.composing(cx) { return; }
        let Some(receipt) = self.editors.as_ref().map(|e| e.receipt.clone()) else { return; };
        if let Err(error) = self.flush_editors(cx) { self.session.set_message(error); return; }
        self.return_jump_keys(cx);
        self._jump_observers = None;
        switch_profile(&mut self.session, profile);
        self.profile = profile;
        // The native shell and its geometry subscription retain this mount.
        if self.popout {
            window.set_window_title(self.title());
        }
        self.editors = Some(self.make_editors(receipt.clone(), window, cx));
        self._jump_observers = Some(self.observe_jump(receipt, window, cx));
        cx.notify();
    }

    fn request_close(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.upgrade() else { return; };
        let Some(receipt) = self.editors.as_ref().map(|e| e.receipt.clone()) else { return; };
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| root.close_table_utility(&receipt, window, cx));
        });
    }

    fn cancel_overwrite_from_key(&mut self, operation: TableExportOperation, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending_overwrite.as_ref().is_some_and(|(_, _, receipt)| receipt.operation == operation) {
            self.pending_overwrite = None;
            self.overwrite_focus_request = Some(OverwriteFocus::Return);
            self.focus.focus(window, cx);
            self.session.set_message("JSON replacement cancelled or table changed.");
            cx.notify();
        }
    }

    fn handle_close_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if window.default_prevented() || !table_close_key(&event.keystroke.key, event.keystroke.modifiers)
            || !self.owns_focus(window, cx) || self.composing(cx) || self.admission.is_fenced()
            || !window.is_window_active() || window.has_active_prompt() || window.has_active_dialog(cx)
        { return false; }
        let contexts = window.context_stack();
        if ["List", "PopupMenu", "Dialog", "AlertDialog"].into_iter()
            .any(|context| context_stack_has_primary(&contexts, context))
        { return false; }
        let Some(presentation) = self.editors.as_ref().filter(|e|
            e.receipt.is_current() && e.host == window.window_handle().window_id()
        ).map(|e| Presentation::capture(&e.receipt)) else { return false; };
        let intent = self.transfer_blockers().close_key_intent();
        if intent != CloseKeyIntent::Blocked && !self.owner_current(presentation, window, cx) {
            return false;
        }
        if !event.is_held {
            match intent {
                CloseKeyIntent::CancelOverwrite => {
                    let operation = self.pending_overwrite.as_ref().map(|(_, _, receipt)| receipt.operation);
                    if let Some(operation) = operation {
                        self.cancel_overwrite_from_key(operation, window, cx);
                    }
                }
                CloseKeyIntent::Close => self.request_close(window, cx),
                CloseKeyIntent::Blocked => {}
            }
        }
        true
    }

    fn return_jump_keys(&mut self, cx: &mut Context<Self>) {
        let held = self.jump.take_owned_keys();
        if !held.is_empty() {
            let root = self.root.clone();
            cx.defer(move |app| {
                let _ = root.update(app, |root, _| root.search_jump_mode.held_owned_vkeys.extend(held));
            });
        }
    }

    fn leave_jump_context(&mut self, receipt: PhysicalKeydown, cx: &mut Context<Self>) -> bool {
        let consumed = self.jump.consume_stale_key(receipt);
        let was_active = self.jump.core.controller.is_active();
        self.return_jump_keys(cx);
        if was_active { cx.notify(); }
        consumed
    }

    fn observe_jump(&self, mount: MountReceipt, window: &mut Window, cx: &mut Context<Self>) -> (Subscription, Subscription, Subscription) {
        let blur_mount = mount.clone();
        let blur = cx.on_focus_out(&self.focus, window, move |view, _, _, cx| {
            if blur_mount.is_current() && view.editors.as_ref().is_some_and(|e| e.receipt.matches(&blur_mount)) {
                view.return_jump_keys(cx);
                cx.notify();
            }
        });
        let resize_mount = mount.clone();
        let resize_blur = cx.on_focus_out(&self.resize_focus, window, move |view, _, _, cx| {
            if resize_mount.is_current() && view.editors.as_ref().is_some_and(|e| e.receipt.matches(&resize_mount)) {
                view.return_jump_keys(cx);
                cx.notify();
            }
        });
        let activation = cx.observe_window_activation(window, move |view, window, cx| {
            if !window.is_window_active() && mount.is_current() && view.editors.as_ref().is_some_and(|e| e.receipt.matches(&mount)) {
                view.return_jump_keys(cx);
                cx.notify();
            }
        });
        (blur, resize_blur, activation)
    }

    fn jump_action<E: IntoElement>(&self, element: E, name: String, label: &str, action: Action, app: &App) -> AnyElement {
        self.jump.wrap(element, name, label, super::table_jump::Target::Action(action), 100, app)
    }

    pub(super) fn handle_table_jump(&mut self, receipt: PhysicalKeydown, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(editors) = &self.editors else { return self.leave_jump_context(receipt, cx); };
        let snapshot = self.session.snapshot();
        let basis = Basis::capture(&snapshot, &editors.receipt);
        if !self.owner_current(basis.presentation, window, cx) || !self.owns_focus(window, cx) {
            return self.leave_jump_context(receipt, cx);
        }
        if !self.jump.core.controller.should_process_key_down(receipt) { return false; }
        let scope = super::table_jump::Scope { basis, overwrite: self.pending_overwrite.as_ref().map(|(_, _, receipt)| receipt.operation), page: snapshot.file_page.as_ref().map(|page| page.start_row()), blocked: self.saving || self.active_picker.is_some() || self.picker.is_some() || self.pending_save.is_some() };
        if self.jump.scope != Some(scope) {
            self.jump.core.controller.retire();
            if self.jump.core.controller.owns_key(receipt.virtual_key) && receipt.held { return true; }
            if self.jump.core.controller.owns_key(receipt.virtual_key) {
                self.jump.core.controller.release_fresh_key(receipt);
            }
            cx.notify();
            return false;
        }
        let frame_slot = self.jump.core.frame.clone();
        let frame = frame_slot.borrow();
        let retired = self.jump.core.controller.reconcile_frame(frame.as_ref());
        let generation = self.jump.core.generation;
        let outcome = self.jump.core.controller.process_key_down(receipt, frame.as_ref(), generation);
        if let Some(id) = outcome.selected_target
            && frame.as_ref().is_some_and(|frame| frame.has_target(&id))
            && let Some(target) = self.jump.target(&id)
        {
            match target {
                super::table_jump::Target::Source if self.pending_overwrite.is_none() && source_editor_visible(&snapshot) =>
                    self.editors.as_ref().unwrap().source.focus_handle(cx).focus(window, cx),
                super::table_jump::Target::Filter if self.pending_overwrite.is_none() && !file_backed(&snapshot) =>
                    self.editors.as_ref().unwrap().filter.focus_handle(cx).focus(window, cx),
                super::table_jump::Target::Delimiter if self.pending_overwrite.is_none() =>
                    self.editors.as_ref().unwrap().delimiter.focus_handle(cx).focus(window, cx),
                super::table_jump::Target::Width if self.pending_overwrite.is_none() =>
                    if let Some(width) = &self.editors.as_ref().unwrap().width {
                        width.focus_handle(cx).focus(window, cx);
                    },
                super::table_jump::Target::Close if self.pending_overwrite.is_none() =>
                    self.request_close(window, cx),
                super::table_jump::Target::Action(action) => self.apply(basis, action, window, cx),
                _ => {}
            }
        }
        if retired || outcome.repaint { cx.notify(); }
        outcome.consumed
    }
    pub(super) fn new(
        _window: &mut Window,
        cx: &mut Context<Self>,
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        policy: Result<TableResourcePolicy, TableResourceError>,
        activity: multi_launcher::activity::ActivityCenter,
        jump_controller: JumpModeController,
    ) -> Self {
        let mut session = TableUtilitySession::new_with_resource_policy(policy);
        session.attach_activity_center(activity);
        let wake = Arc::new(HashWakeSignal::default());
        let receiver = wake.clone();
        cx.spawn(async move |weak, cx| {
            while receiver.wait().await {
                if weak
                    .update(cx, |view, cx| {
                        if view.is_open() {
                            view.session.poll();
                            view.retire_stale_file_intents();
                            view.finish_copy();
                            view.finish_save(cx);
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        Self {
            jump: super::table_jump::TableJump::new(jump_controller),
            root,
            owner: MountOwner::default(),
            native: None,
            popout: false,
            rehosting: false,
            transfer_source: None,
            focus: cx.focus_handle(),
            overwrite_cancel_focus: cx.focus_handle(),
            save_json_focus: cx.focus_handle(),
            overwrite_focus_request: None,
            resize_focus: cx.focus_handle(),
            _jump_observers: None,
            admission,
            session,
            wake,
            profile: TableUtilityProfile::Table,
            editors: None,
            diagnostics: false,
            clipboard: Arc::new(ArboardClipboardBackend),
            pending_copy: None,
            picker: None,
            pending_save: None,
            pending_overwrite: None,
            saving: false,
            next_picker: 0,
            active_picker: None,
            file_history: Vec::new(),
            file_history_basis: None,
            file_grid_scroll: ScrollHandle::new(),
            file_columns_scroll: ScrollHandle::new(),
            file_grid_source: None,
            pending_file_navigation: None,
            include_headers: false,
            json_shape: TableJsonShape::Auto,
        }
    }

    pub(super) fn open(
        &mut self,
        profile: TableUtilityProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<MountReceipt, String> {
        if self.admission.is_fenced() {
            return Err("The launcher is restarting.".into());
        }
        let changed = self.profile != profile;
        if changed {
            switch_profile(&mut self.session, profile);
            self.profile = profile;
        }
        let signal = self.wake.clone();
        self.session
            .open_with_wake(Arc::new(move || signal.notify()))?;
        self.return_jump_keys(cx);
        let receipt = self.owner.attach();
        self.editors = Some(self.make_editors(receipt.clone(), window, cx));
        self.native = checked_native_window(window).ok().flatten();
        self._jump_observers = Some(self.observe_jump(receipt.clone(), window, cx));
        self.retire_stale_file_intents();
        cx.notify();
        Ok(receipt)
    }

    pub(super) fn close(&mut self, cx: &mut Context<Self>) {
        self.pending_copy = None;
        self.picker = None;
        self.pending_save = None;
        self.pending_overwrite = None;
        self.overwrite_focus_request = None;
        self.return_jump_keys(cx);
        self.owner.retire();
        self._jump_observers = None;
        self.editors = None;
        self.native = None;
        self.popout = false;
        self.rehosting = false;
        self.transfer_source = None;
        self.session.close();
        cx.notify();
    }
    pub(super) fn is_open(&self) -> bool {
        self.editors.is_some()
    }
    pub(super) fn title(&self) -> &'static str {
        if self.profile.is_csv() {
            "CSV Viewer"
        } else {
            "Table Utility"
        }
    }
    pub(super) fn focus_source(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(e) = &self.editors
            && e.receipt.is_current()
            && e.host == window.window_handle().window_id()
            && !self.admission.is_fenced()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            if self.pending_overwrite.is_some() {
                self.overwrite_cancel_focus.focus(window, cx);
            } else if source_editor_visible(&self.session.snapshot()) {
                e.source.focus_handle(cx).focus(window, cx);
            } else {
                self.focus.focus(window, cx);
            }
        }
    }

    fn handoff_hidden_input_focus(
        &self, presentation: Presentation, replacing_with_large_file: bool,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        let Some(editors) = &self.editors else { return; };
        if !self.current(presentation, window, cx)
            || self.active_picker.is_some() || self.picker.is_some()
            || {
                let snapshot = self.session.snapshot();
                let composing = self.composing(cx);
                let source = source_focus_handoff_required(
                    source_editor_visible(&snapshot) && !replacing_with_large_file,
                    editors.source.focus_handle(cx).is_focused(window), composing,
                );
                let filter = source_focus_handoff_required(
                    !file_backed(&snapshot) && !replacing_with_large_file,
                    editors.filter.focus_handle(cx).is_focused(window), composing,
                );
                !source && !filter
            }
        {
            return;
        }
        // The source can disappear after a file scan or a large text load.
        // Keep focus in this host so Escape and Jump still reach its frame.
        self.focus.focus(window, cx);
    }

    // Only event delivery may read the root. Opening, focusing and rendering can
    // run under an existing mutable lease of the root entity.
    fn current(
        &self,
        presentation: Presentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.pending_overwrite.is_none() && self.owner_current(presentation, window, cx)
    }

    // The confirmation owns input while it is present. Only its explicit
    // decision and cancellation paths may use this broader owner check.
    fn owner_current(
        &self,
        presentation: Presentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.admission.is_fenced() || self.saving || self.rehosting
            || !self.editors.as_ref().is_some_and(|e| {
                e.host == window.window_handle().window_id() && presentation.current(&e.receipt)
            })
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
        {
            return false;
        }
        let contexts = window.context_stack();
        !context_stack_has_primary(&contexts, "Dialog")
            && !context_stack_has_primary(&contexts, "AlertDialog")
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                (if self.popout {
                    root.table_utility_popup.as_ref().is_some_and(|popup| popup.window.window_id() == window.window_handle().window_id() && popup.native == self.native)
                        && json_utility::native_host_current(&root.root_visibility, root.root_visibility.request_revision.load(Ordering::Acquire), self.native, true)
                } else { root.floating_workspace.is_mounted(
                    FLOATING_KEY,
                    MountIdentity {
                        generation: presentation.generation,
                        session_epoch: presentation.owner,
                    },
                ) && root.floating_workspace_host_is_current() })
                    && root.table_utility_view.as_ref().is_some_and(|view| view.entity_id() == cx.entity_id())
                    && root.action_sheet.is_none()
                    && root.context_favorite_popup.is_none()
                    && !root.file_menu_open
                    && !root.settings_menu_open
                    && !root.help_menu_open
            })
    }

    fn make_editors(
        &self,
        receipt: MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Editors {
        let presentation = Presentation::capture(&receipt);
        let source_value = if self.session.snapshot().source_is_editable() {
            self.session.source().to_owned()
        } else {
            String::new()
        };
        let source = cx.new(|cx| {
            TextareaState::new(window, cx)
                .default_value(source_value)
                .auto_grow(5, 5)
        });
        let filter = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(self.session.view_options().filter.clone())
                .placeholder("case-insensitive literal search")
        });
        let mut subscriptions = vec![
            cx.subscribe_in(
                &source,
                window,
                move |view, editor, event: &InputEvent, window, cx| {
                    if !matches!(event, InputEvent::Change)
                        || !view.editors.as_ref().is_some_and(|e| e.source == *editor)
                        || !view.session.snapshot().source_is_editable()
                    {
                        return;
                    }
                    let next = editor.read(cx).value().to_string();
                    if next == view.session.source() {
                        return;
                    }
                    if !view.current(presentation, window, cx) {
                        let old = view.session.source().to_owned();
                        editor.update(cx, |input, cx| input.set_value(old, window, cx));
                        return;
                    }
                    if let Err(message) = view.session.inline_source_changed(next) {
                        let old = view.session.source().to_owned();
                        editor.update(cx, |input, cx| input.set_value(old, window, cx));
                        view.session.set_message(message);
                    }
                    cx.notify();
                },
            ),
            cx.subscribe_in(
                &filter,
                window,
                move |view, editor, event: &InputEvent, window, cx| {
                    if matches!(event, InputEvent::Change)
                        && view.editors.as_ref().is_some_and(|e| e.filter == *editor)
                        && !file_backed(&view.session.snapshot())
                    {
                        let next = editor.read(cx).value().to_string();
                        if next == view.session.view_options().filter {
                            return;
                        }
                        if !view.current(presentation, window, cx) {
                            let old = view.session.view_options().filter.clone();
                            editor.update(cx, |input, cx| input.set_value(old, window, cx));
                            return;
                        }
                        view.session.set_filter(next);
                        cx.notify();
                    }
                },
            ),
        ];
        let mut selector = |items: Vec<Setting>, value: Setting| {
            let selected = items
                .iter()
                .position(|item| *item == value)
                .map(IndexPath::new);
            let selector = cx.new(|cx| SelectState::new(items, selected, window, cx));
            subscriptions.push(cx.subscribe_in(
                &selector,
                window,
                move |view, editor, event: &SelectEvent<Vec<Setting>>, window, cx| {
                    let SelectEvent::Confirm(Some(value)) = event else {
                        return;
                    };
                    if editor.read(cx).selected_value() != Some(value)
                        || !view.editors.as_ref().is_some_and(|e| {
                            e.delimiter == *editor || e.width.as_ref() == Some(editor)
                        })
                    {
                        return;
                    }
                    if !view.current(presentation, window, cx) {
                        let options = view.session.parse_options();
                        let old = match *value {
                            Setting::Delimiter(_) => Setting::Delimiter(options.delimiter),
                            Setting::Width(_) => Setting::Width(options.row_width),
                        };
                        if old != *value {
                            editor
                                .update(cx, |input, cx| input.set_selected_value(&old, window, cx));
                        }
                        return;
                    }
                    match *value {
                        Setting::Delimiter(choice) => view.session.set_delimiter(choice),
                        Setting::Width(row_width) => {
                            let mut options = view.session.parse_options();
                            options.row_width = row_width;
                            view.session.set_parse_options(options);
                        }
                    }
                    cx.notify();
                },
            ));
            selector
        };
        let mut delimiters = vec![];
        if !self.profile.is_csv() {
            delimiters.push(Setting::Delimiter(DelimiterChoice::Auto));
        }
        delimiters.extend(
            [TableDelimiter::Comma, TableDelimiter::Tab]
                .map(|d| Setting::Delimiter(DelimiterChoice::Explicit(d))),
        );
        let options = self.session.parse_options();
        let delimiter = selector(delimiters, Setting::Delimiter(options.delimiter));
        let width = (!self.profile.is_csv()).then(|| {
            selector(
                vec![
                    Setting::Width(RowWidthPolicy::Lenient),
                    Setting::Width(RowWidthPolicy::Strict),
                ],
                Setting::Width(options.row_width),
            )
        });
        Editors {
            receipt,
            host: window.window_handle().window_id(),
            display_revision: self.session.snapshot().source_display_revision,
            source,
            filter,
            delimiter,
            width,
            _subscriptions: subscriptions,
        }
    }

    fn apply(&mut self, basis: Basis, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let pending = self.pending_overwrite.as_ref().map(|(basis, _, receipt)| (*basis, receipt.operation));
        let permitted = main_action_allowed(pending, basis, &action);
        if !permitted || !self.owner_current(basis.presentation, window, cx)
            || !self
                .editors
                .as_ref()
                .is_some_and(|e| Basis::capture(&self.session.snapshot(), &e.receipt) == basis)
        {
            return;
        }
        match action {
            Action::OpenFile(large) => self.choose_file(basis, Some(large), window, cx),
            Action::SaveJson => self.choose_file(basis, None, window, cx),
            Action::ConfirmOverwrite(_, confirm) => {
                if let Some((captured, target, receipt)) = self.pending_overwrite.take() {
                    self.overwrite_focus_request = Some(OverwriteFocus::Return);
                    self.focus.focus(window, cx);
                    if confirm && captured == basis && self.session.export_receipt_is_current(&receipt) {
                        self.publish_json(captured, target, receipt, true, cx);
                    } else { self.session.set_message("JSON replacement cancelled or table changed."); }
                }
            },
            Action::Paste => match paste_source(&mut self.session, self.clipboard.as_ref()) {
                Ok(()) => {
                    let source = if self.session.snapshot().source_is_editable() {
                        self.session.source().to_owned()
                    } else {
                        String::new()
                    };
                    if let Some(editors) = &self.editors {
                        editors
                            .source
                            .update(cx, |editor, cx| editor.set_value(source, window, cx));
                    }
                    self.session.set_message("Clipboard text loaded; parsing…");
                }
                Err(error) => self.session.set_message(error),
            },
            Action::Copy(kind) => {
                let snapshot = self.session.snapshot();
                if !snapshot.can_export() || self.pending_copy.is_some() {
                    return;
                }
                let headers = match kind {
                    TableExportKind::Delimited(_) => snapshot
                        .document
                        .as_ref()
                        .is_some_and(|doc| doc.options().has_header),
                    TableExportKind::Tsv => self.include_headers,
                    TableExportKind::Json(_) => false,
                };
                match self.session.request_export(kind, headers) {
                    Ok(operation) => self.pending_copy = Some((operation, basis)),
                    Err(error) => self.session.set_message(error),
                }
            }
            Action::CopyPreviousCsv => {
                let snapshot = self.session.snapshot();
                if self.profile.is_csv()
                    && previous_csv_ready(&snapshot)
                    && self.pending_copy.is_none()
                    && let Some(document) = snapshot.document.as_ref()
                {
                    match self.session.request_export_previous_valid(
                        TableExportKind::Delimited(document.delimiter()),
                        document.options().has_header,
                    ) {
                        Ok(operation) => self.pending_copy = Some((operation, basis)),
                        Err(error) => self.session.set_message(error),
                    }
                }
            }
            Action::Headers(value) => self.include_headers = value,
            Action::JsonShape(value) => self.json_shape = value,
            Action::Header(value) => self.session.set_has_header(value),
            Action::Parse => self.session.request_parse(),
            Action::Diagnostics => self.diagnostics = !self.diagnostics,
            Action::Column(index, selected) => self.session.set_column_selected(index, selected),
            Action::Row(id, selected) => self.session.set_row_selected(id, selected),
            Action::FileRow(page, id, selected) => {
                if page.current(&self.session.snapshot(), id) {
                    self.session.set_file_row_selected(id, selected);
                }
            }
            Action::FilePage(direction) => {
                let snapshot = self.session.snapshot();
                if let Some(page) = snapshot.file_page.as_ref()
                    && let Some(source) = snapshot.accepted_source.as_ref().and_then(|source| source.file_source())
                    && !snapshot.file_page_pending
                    && page.source_id() == source.id()
                {
                    let current = page.start_row();
                    if let Some(start) = file_page_target(
                        direction, current, page.next_row(), source.row_count(), &self.file_history,
                    ) {
                        match self.session.request_file_page(start) {
                            Ok(()) => {
                                let snapshot = self.session.snapshot();
                                self.pending_file_navigation = Some((direction, current, start));
                                self.file_history_basis = Some((snapshot.source_revision, snapshot.view_revision));
                            },
                            Err(message) => self.session.set_message(message),
                        }
                    }
                }
            },
            Action::Sort(column) => {
                let descending = self.session.view_options().sort.is_some_and(|sort| {
                    sort.column == column && sort.direction == TableSortDirection::Ascending
                });
                self.session.set_sort(Some(TableSort {
                    column,
                    mode: self.profile.sort_mode(),
                    direction: if descending {
                        TableSortDirection::Descending
                    } else {
                        TableSortDirection::Ascending
                    },
                }));
            }
        }
        cx.notify();
    }

    fn retire_stale_file_intents(&mut self) {
        let snapshot = self.session.snapshot();
        let source_id = snapshot.accepted_source.as_ref().and_then(|source| source.file_id());
        if self.file_grid_source != source_id {
            self.file_grid_source = source_id;
            self.file_grid_scroll.set_offset(point(px(0.), px(0.)));
            self.file_columns_scroll.set_offset(point(px(0.), px(0.)));
        } else if let Some(page) = snapshot.file_page.as_ref().filter(|page| Some(page.source_id()) == source_id) {
            let viewport = self.file_grid_scroll.bounds().size.width.as_f32();
            let offset = -self.file_grid_scroll.offset().x.as_f32();
            if viewport > 0. {
                let clamped = file_grid_offset(page.source_columns().len(), offset, viewport);
                if clamped != offset {
                    self.file_grid_scroll.set_offset(point(px(-clamped), px(0.)));
                }
            }
        }
        let mount = self.editors.as_ref().map(|editors| &editors.receipt);
        let fenced = self.admission.is_fenced();
        if self.picker.as_ref().is_some_and(|(_, basis)| !copy_basis_current(*basis, &snapshot, mount, fenced)) {
            self.picker = None;
        }
        if self.pending_save.as_ref().is_some_and(|(_, basis, _)| !copy_basis_current(*basis, &snapshot, mount, fenced)) {
            self.pending_save = None;
        }
        if self.pending_overwrite.as_ref().is_some_and(|(basis, _, receipt)| !copy_basis_current(*basis, &snapshot, mount, fenced)
            || !self.session.export_receipt_is_current(receipt)) {
            self.pending_overwrite = None;
            self.overwrite_focus_request = Some(OverwriteFocus::Return);
            self.session.set_message("The table changed; the captured JSON export was discarded.");
        }
        let history_basis = (snapshot.source_revision, snapshot.view_revision);
        if self.file_history_basis != Some(history_basis) {
            self.file_history.clear();
            self.pending_file_navigation = None;
            self.file_history_basis = Some(history_basis);
        } else if !snapshot.file_page_pending
            && let Some((direction, current, requested)) = self.pending_file_navigation.take()
            && snapshot.file_page.as_ref().is_some_and(|page| page.start_row() == requested)
        {
            record_file_page_navigation(&mut self.file_history, direction, current, requested);
        }
    }

    fn choose_file(&mut self, basis: Basis, large: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_picker.is_some() || self.picker.is_some() || self.pending_save.is_some() || self.pending_overwrite.is_some() || self.saving {
            return;
        }
        let Some(native) = checked_active_dialog_owner(window).ok().flatten() else { return };
        let Some(permit) = self.admission.admit() else { return };
        let Some(editors) = &self.editors else { return };
        let receipt = editors.receipt.clone();
        let worker_receipt = receipt.clone();
        let host = window.window_handle();
        let admission = self.admission.clone();
        self.next_picker = self.next_picker.wrapping_add(1);
        let attempt = self.next_picker;
        self.picker = Some((attempt, basis));
        self.active_picker = Some(attempt);
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let shape = self.json_shape;
        let task = cx.background_executor().spawn(async move {
            if !worker_receipt.is_current() || admission.is_fenced()
                || !native_window_is_valid(native)
                || current_foreground_identity() != Some(native.identity) {
                return None;
            }
            if large.is_some() {
                picker.add_filter("Delimited text", &["csv", "tsv", "txt"]).pick_file()
            } else { picker.add_filter("JSON", &["json"]).save_file() }
        });
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let selected = task.await;
            let Some(entity) = weak.upgrade() else { return };
            let delivered = update_kit_window_content(host, &entity, cx, |view, window, cx| {
                if view.active_picker == Some(attempt) { view.active_picker = None; }
                if view.picker != Some((attempt, basis)) { return; }
                view.picker = None;
                if checked_native_window(window).ok().flatten() == Some(native)
                    && view.editors.as_ref().is_some_and(|editors| editors.host == window.window_handle().window_id())
                    && copy_basis_current(basis, &view.session.snapshot(),
                        view.editors.as_ref().map(|editors| &editors.receipt), view.admission.is_fenced())
                    && let Some(path) = selected {
                    if let Some(large) = large {
                        match request_open_file(&mut view.session, view.profile, path, large) {
                            Ok(()) if large => view.handoff_hidden_input_focus(basis.presentation, true, window, cx),
                            Ok(()) => {}
                            Err(message) => view.session.set_message(message),
                        }
                    } else if view.json_shape == shape {
                        match view.session.request_export(TableExportKind::Json(shape), false) {
                            Ok(operation) => view.pending_save = Some((operation, basis, path)),
                            Err(message) => view.session.set_message(message),
                        }
                    }
                }
                cx.notify();
            });
            if delivered.is_err() {
                let _ = weak.update(cx, |view, cx| {
                    if view.active_picker == Some(attempt) { view.active_picker = None; }
                    if view.picker == Some((attempt, basis)) { view.picker = None; }
                    cx.notify();
                });
            }
        }).detach();
    }
    fn finish_save(&mut self, cx: &mut Context<Self>) {
        let Some((operation, basis, target)) = self.pending_save.take() else { return; };
        if let Some(receipt) = self.session.take_export_receipt(operation) {
            if copy_basis_current(basis, &self.session.snapshot(),
                self.editors.as_ref().map(|editors| &editors.receipt), self.admission.is_fenced())
                && self.session.export_receipt_is_current(&receipt) {
                self.publish_json(basis, target, receipt, false, cx);
            } else {
                self.session.set_message("The selected table changed before it could be saved.");
            }
        } else if self.session.snapshot().export_pending == Some(operation) {
            self.pending_save = Some((operation, basis, target));
        }
    }

    fn publish_json(&mut self, basis: Basis, target: std::path::PathBuf,
        receipt: multi_launcher::table_utility_session::TableExportReceipt,
        overwrite: bool, cx: &mut Context<Self>) {
        use multi_launcher::table_utility::publication::{SaveOutcome, resolve_target, save_export_target};
        if self.saving || !copy_basis_current(basis, &self.session.snapshot(),
            self.editors.as_ref().map(|editors| &editors.receipt), self.admission.is_fenced())
            || !self.session.export_receipt_is_current(&receipt) { return; }
        let Some(permit) = self.admission.admit() else { return; };
        let mount = self.editors.as_ref().unwrap().receipt.clone();
        let worker_mount = mount.clone();
        let source = self.session.snapshot().source_path;
        let admission = self.admission.clone();
        let output = receipt.clone();
        self.saving = true;
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            if !worker_mount.is_current() || admission.is_fenced() {
                return Err("The table mount retired before saving.".to_owned());
            }
            let target = resolve_target(&target)?;
            let TableExportPayload::Json(json) = output.payload.as_ref() else {
                return Err("The selected output is not JSON.".into());
            };
            let outcome = save_export_target(source.as_deref(), &target, json.text.as_bytes(), overwrite)?;
            Ok((outcome, target))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                view.saving = false;
                if copy_basis_current(basis, &view.session.snapshot(),
                    view.editors.as_ref().map(|editors| &editors.receipt), view.admission.is_fenced()) {
                    match result {
                        Ok((SaveOutcome::Saved, _)) => view.session.set_message("Saved the selected table as JSON."),
                        Ok((SaveOutcome::OverwriteRequired, target)) => {
                            view.overwrite_focus_request = Some(OverwriteFocus::Confirm(receipt.operation));
                            view.pending_overwrite = Some((basis, target, receipt));
                            view.session.set_message("The file exists. Confirm replacement to continue.");
                        }
                        Err(message) => view.session.set_message(message),
                    }
                }
                cx.notify();
            });
        }).detach();
    }
    fn finish_copy(&mut self) {
        let Some((operation, basis)) = self.pending_copy else {
            return;
        };
        if let Some(receipt) = self.session.take_export_receipt(operation) {
            self.pending_copy = None;
            let current = copy_basis_current(
                basis,
                &self.session.snapshot(),
                self.editors.as_ref().map(|editors| &editors.receipt),
                self.admission.is_fenced(),
            );
            if !current || !self.session.export_receipt_is_current(&receipt) {
                self.session
                    .set_message("The selected table changed before the output could be used.");
                return;
            }
            match write_copy(self.clipboard.as_ref(), &receipt) {
                Ok(()) => {
                    let message = match receipt.payload.as_ref() {
                        TableExportPayload::Json(json)
                            if let Some(reason) = json.fallback_reason =>
                        {
                            format!(
                                "Copied JSON arrays because {}.",
                                fallback_reason_text(reason)
                            )
                        }
                        _ => "Copied the current table selection.".into(),
                    };
                    self.session.set_message(message);
                }
                Err(error) => self.session.set_message(clipboard_message(&error)),
            }
        } else if self.session.snapshot().export_pending != Some(operation) {
            self.pending_copy = None;
        }
    }

    fn source_and_output_controls(
        &self,
        snapshot: &TableSessionSnapshot,
        basis: Basis,
        cx: &mut Context<Self>,
    ) -> (AnyElement, AnyElement) {
        let ready = snapshot.can_export() && self.active_picker.is_none() && self.pending_copy.is_none() && self.pending_save.is_none() && !self.saving && self.pending_overwrite.is_none() && self.picker.is_none();
        let mut controls = div().flex().flex_wrap().items_center().gap_2();
        let button = |id: &'static str, label: &'static str, enabled: bool, action: Action| {
            let click_action = action.clone();
            let element = Button::new(id)
                .small()
                .label(label)
                .disabled(!enabled || self.admission.is_fenced())
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.apply(basis, click_action.clone(), window, cx);
                }));
            let element = if id == "table-save-json" {
                element.track_focus(&self.save_json_focus).tab_stop(true)
            } else { element };
            if enabled && !self.admission.is_fenced() {
                self.jump_action(element, id.into(), label, action, cx)
            } else {
                element.into_any_element()
            }
        };
        let source = div().flex().flex_wrap().items_center().gap_2()
            .child(button("table-paste", "Paste Text", true, Action::Paste))
            .child(button("table-open-file", "Open File", self.active_picker.is_none() && self.picker.is_none(), Action::OpenFile(false)))
            .child(button("table-open-large", "Open Large File", self.active_picker.is_none() && self.picker.is_none(), Action::OpenFile(true)));
        if self.profile.is_csv() {
            if let Some(document) = &snapshot.document {
                controls = controls.child(button(
                    "table-copy-csv",
                    "Copy Selected CSV",
                    ready,
                    Action::Copy(TableExportKind::Delimited(document.delimiter())),
                ));
                controls = controls.child(button(
                    "table-copy-previous-csv",
                    "Copy Previous Valid CSV",
                    previous_csv_ready(snapshot) && self.pending_copy.is_none(),
                    Action::CopyPreviousCsv,
                ));
            }
        } else {
            controls = controls
                .child(button(
                    "table-headers",
                    if self.include_headers {
                        "Include TSV headers ✓"
                    } else {
                        "Include TSV headers"
                    },
                    true,
                    Action::Headers(!self.include_headers),
                ))
                .child(button(
                    "table-copy-tsv",
                    "Copy Selected Columns",
                    ready,
                    Action::Copy(TableExportKind::Tsv),
                ));
        }
        let objects_available = json_object_availability(snapshot) == Some(TableObjectShapeAvailability::Available);
        for (id, label, shape) in [
            ("table-json-auto", "Auto", TableJsonShape::Auto),
            ("table-json-objects", "Objects", TableJsonShape::Objects),
            ("table-json-arrays", "Arrays", TableJsonShape::Arrays),
        ] {
            let selected = self.json_shape == shape;
            controls = controls.child(button(
                id,
                if selected {
                    match shape {
                        TableJsonShape::Auto => "Auto ✓",
                        TableJsonShape::Objects => "Objects ✓",
                        TableJsonShape::Arrays => "Arrays ✓",
                    }
                } else {
                    label
                },
                shape != TableJsonShape::Objects || objects_available,
                Action::JsonShape(shape),
            ));
        }
        let output = controls
            .child(button("table-save-json", "Save JSON As", ready && (self.json_shape != TableJsonShape::Objects || objects_available), Action::SaveJson))
            .child(button(
                "table-copy-json",
                "Copy JSON",
                ready && (self.json_shape != TableJsonShape::Objects || objects_available),
                Action::Copy(TableExportKind::Json(self.json_shape)),
            ))
            .into_any_element();
        (source.into_any_element(), output)
    }

    fn overwrite_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some((basis, target, receipt)) = &self.pending_overwrite else { return div().into_any_element(); };
        let basis = *basis;
        let operation = receipt.operation;
        let button = |id: &'static str, label: &'static str, confirm: bool| {
            let action = Action::ConfirmOverwrite(operation, confirm);
            let click_action = action.clone();
            let element = Button::new(id).small().label(label).tab_stop(true)
                .disabled(self.admission.is_fenced())
                .on_click(cx.listener(move |view, _, window, cx| view.apply(basis, click_action.clone(), window, cx)));
            let element = if !confirm { element.track_focus(&self.overwrite_cancel_focus) } else { element };
            self.jump_action(element, id.into(), label, action, cx)
        };
        div().flex().flex_col().gap_2().p_2()
            .child("The destination already exists. Replace it with this captured export?")
            .child(Label::new(format!("Destination: {}", target.display())).id("table-overwrite-destination")
                .w_full().min_w(px(0.)).whitespace_normal())
            .child(div().flex().gap_2()
                .child(button("table-replace-json", "Replace JSON", true))
                .child(button("table-cancel-json", "Cancel", false)))
            .into_any_element()
    }

    fn finish_overwrite_focus(&mut self, request: OverwriteFocus, presentation: Presentation, window: &mut Window, cx: &mut Context<Self>) {
        if self.overwrite_focus_request != Some(request) || self.composing(cx)
            || !self.owner_current(presentation, window, cx) { return; }
        match request {
            OverwriteFocus::Confirm(operation) if self.pending_overwrite.as_ref().is_some_and(|(_, _, receipt)| receipt.operation == operation) => {
                self.overwrite_cancel_focus.focus(window, cx);
            }
            OverwriteFocus::Return if self.pending_overwrite.is_none() => {
                let snapshot = self.session.snapshot();
                if snapshot.can_export() && (self.json_shape != TableJsonShape::Objects || json_object_availability(&snapshot) == Some(TableObjectShapeAvailability::Available))
                    && self.active_picker.is_none() && self.picker.is_none() && self.pending_save.is_none()
                {
                    self.save_json_focus.focus(window, cx);
                } else { self.focus.focus(window, cx); }
            }
            _ => {}
        }
        self.overwrite_focus_request = None;
    }
}

fn scan_preview_row<'a>(ordinal: u64, cells: impl Iterator<Item = &'a str>) -> String {
    let mut row = format!("Row {}", ordinal.saturating_add(1));
    for cell in cells.take(5) {
        row.push_str("    ");
        row.push_str(&bounded_cell_preview(cell, 128));
    }
    row
}

fn accepted_file_details(snapshot: &TableSessionSnapshot) -> Option<(String, Option<String>)> {
    let source = snapshot.accepted_source.as_ref()?.file_source()?;
    Some((
        format!("{} bytes · {} validated rows · {} columns",
            source.byte_count(), source.row_count(), source.column_count()),
        snapshot.source_path.as_ref().map(|path| path.display().to_string()),
    ))
}

fn file_page_target(
    direction: FilePageMove, start: u64, next: u64, total: u64, history: &[u64],
) -> Option<u64> {
    let page_rows = TABLE_FILE_PAGE_MAX_ROWS as u64;
    let last = total.saturating_sub(1) / page_rows * page_rows;
    match direction {
        FilePageMove::First if start > 0 => Some(0),
        FilePageMove::Previous if start > 0 => Some(
            history.last().copied().filter(|&previous| previous < start)
                .unwrap_or_else(|| start.saturating_sub(page_rows)),
        ),
        FilePageMove::Next if next > start && next < total => Some(next),
        FilePageMove::Last if next > start && next < total => {
            Some(if last > start { last } else { total.saturating_sub(1) })
        }
        _ => None,
    }
}

fn record_file_page_navigation(history: &mut Vec<u64>, direction: FilePageMove, current: u64, requested: u64) {
    match direction {
        FilePageMove::Next => history.push(current),
        FilePageMove::Previous if history.last().copied() == Some(requested) => {
            history.pop();
        }
        FilePageMove::First | FilePageMove::Previous | FilePageMove::Last => history.clear(),
    }
}

fn request_open_file(session: &mut TableUtilitySession, profile: TableUtilityProfile, path: std::path::PathBuf, large: bool) -> Result<(), String> {
    let options = session.parse_options();
    let detected = path.extension().and_then(|ext| ext.to_str()).and_then(|ext| {
        if ext.eq_ignore_ascii_case("csv") { Some(TableDelimiter::Comma) }
        else if ext.eq_ignore_ascii_case("tsv") { Some(TableDelimiter::Tab) }
        else { None }
    });
    let delimiter = if profile.is_csv() {
        detected.map(DelimiterChoice::Explicit).unwrap_or(options.delimiter)
    } else { options.delimiter };
    if large {
        session.request_file_backed_source(path, TableFileParseOptions {
            profile, delimiter, has_header: options.has_header,
            strict_width: options.row_width == RowWidthPolicy::Strict,
        })
    } else {
        if delimiter != options.delimiter { session.set_delimiter(delimiter); }
        session.request_file_read(path)
    }
}
fn copy_basis_current(
    basis: Basis,
    snapshot: &TableSessionSnapshot,
    receipt: Option<&MountReceipt>,
    fenced: bool,
) -> bool {
    !fenced
        && receipt.is_some_and(|receipt| {
            basis.presentation.current(receipt) && Basis::capture(snapshot, receipt) == basis
        })
}

fn previous_csv_ready(snapshot: &TableSessionSnapshot) -> bool {
    let (Some(document), Some(projection)) =
        (snapshot.document.as_deref(), snapshot.projection.as_deref())
    else {
        return false;
    };
    snapshot.has_previous_valid_data()
        && !snapshot.reading_source
        && !matches!(
            snapshot.source_load_state,
            multi_launcher::table_utility_session::TableSourceLoadState::Reading(_)
        )
        && !matches!(snapshot.parse_state, TableParseState::Pending(_))
        && snapshot.projection_state == TableProjectionState::Ready(snapshot.view_revision)
        && projection.document_id() == document.id()
        && document.options().row_width == RowWidthPolicy::Strict
        && document.options().limits
            == multi_launcher::table_utility::TableResourceLimits::strict_csv_route()
        && snapshot.selected_visible_row_count > 0
        && !snapshot.selected_column_indices().is_empty()
}

fn fallback_reason_text(
    reason: multi_launcher::table_utility::JsonShapeFallbackReason,
) -> &'static str {
    use multi_launcher::table_utility::JsonShapeFallbackReason;
    match reason {
        JsonShapeFallbackReason::HeadersDisabled => "headers are disabled",
        JsonShapeFallbackReason::HeaderMissing => "one or more headers are missing",
        JsonShapeFallbackReason::EmptyHeader => "a selected header is empty",
        JsonShapeFallbackReason::DuplicateHeader => "selected headers are not unique",
    }
}

fn json_object_availability(snapshot: &TableSessionSnapshot) -> Option<TableObjectShapeAvailability> {
    let (document, projection) = snapshot.document.as_deref().zip(snapshot.projection.as_deref())?;
    projection.json_objects_availability(document, &snapshot.selected_column_indices()).ok()
}

fn paste_source(
    session: &mut TableUtilitySession,
    clipboard: &dyn ClipboardBackend,
) -> Result<(), String> {
    let text = clipboard
        .read_text()
        .map_err(|error| clipboard_message(&error).to_owned())?;
    session.paste_source(text)
}

fn write_copy(
    clipboard: &dyn ClipboardBackend,
    receipt: &multi_launcher::table_utility_session::TableExportReceipt,
) -> Result<(), ClipboardError> {
    let text = match receipt.payload.as_ref() {
        TableExportPayload::Tsv(text) | TableExportPayload::Delimited { text, .. } => text.as_str(),
        TableExportPayload::Json(json) => &json.text,
    };
    clipboard.write_text(text)
}

fn clipboard_message(error: &ClipboardError) -> &'static str {
    match error {
        ClipboardError::NonText => "The clipboard does not contain text.",
        ClipboardError::Busy(_) | ClipboardError::Transient(_) => {
            "The clipboard is busy. Try the action again."
        }
        ClipboardError::InvalidContent(_) => "The clipboard text could not be read.",
        _ => "The clipboard operation failed.",
    }
}

impl Drop for TableUtilityView {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn check(
    owner: WeakEntity<TableUtilityView>,
    jump: &super::table_jump::TableJump,
    app: &App,
    basis: Basis,
    id: String,
    label: String,
    checked: bool,
    action: impl Fn(bool) -> Action + 'static,
) -> AnyElement {
    check_enabled(owner, jump, app, basis, id, label, checked, true, action)
}

fn check_enabled(
    owner: WeakEntity<TableUtilityView>,
    jump: &super::table_jump::TableJump,
    app: &App,
    basis: Basis,
    id: String,
    label: String,
    checked: bool,
    enabled: bool,
    action: impl Fn(bool) -> Action + 'static,
) -> AnyElement {
    check_with_label(owner, jump, app, basis, id, label, checked, enabled, false, action)
}

fn check_with_label(
    owner: WeakEntity<TableUtilityView>,
    jump: &super::table_jump::TableJump,
    app: &App,
    basis: Basis,
    id: String,
    label: String,
    checked: bool,
    enabled: bool,
    show_label: bool,
    action: impl Fn(bool) -> Action + 'static,
) -> AnyElement {
    let target = action(!checked);
    let indicator = CheckboxIndicator::new()
        .checked(checked)
        .size(px(16.))
        .flex_shrink_0()
        .border_1()
        .child(if checked { "✓" } else { "" });
    let contents = if show_label {
        div().flex().items_center().min_w_0().gap_1()
            .child(indicator).child(Label::new(label.clone()).truncate()).into_any_element()
    } else {
        indicator.into_any_element()
    };
    let element = Checkbox::new(SharedString::from(id.clone()))
        .checked(checked)
        .disabled(!enabled)
        .accessibility_label(label.clone())
        .when(show_label, |element| element.w_full().min_w_0().overflow_hidden())
        .on_change(move |state, _, window, app| {
            if !enabled { return; }
            let _ = owner.update(app, |view, cx| {
                view.apply(basis, action(state == CheckboxState::Checked), window, cx);
            });
        })
        .child(contents);
    if enabled {
        jump.wrap(element, id, &label, super::table_jump::Target::Action(target), 200, app)
    } else {
        element.into_any_element()
    }
}

impl TableUtilityView {
    #[inline(never)]
    fn controls(
        &self,
        e: &Editors,
        s: &TableSessionSnapshot,
        basis: Basis,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(
                div().w(px(145.)).child(
                    self.jump.wrap(Select::new(&e.delimiter)
                        .small()
                        .id("table-delimiter")
                        .accessibility_label("Delimiter"), "delimiter".into(), "Delimiter", super::table_jump::Target::Delimiter, 2, cx),
                ),
            )
            .child(check(
                cx.entity().downgrade(), &self.jump, cx,
                basis,
                "table-header".into(),
                "Has Header".into(),
                s.parse_options.has_header,
                Action::Header,
            ))
            .child("Has Header");
        row = if let Some(width) = &e.width {
            row.child(
                div().w(px(165.)).child(
                    self.jump.wrap(Select::new(width)
                        .small()
                        .id("table-width")
                        .accessibility_label("Row widths"), "width".into(), "Row widths", super::table_jump::Target::Width, 3, cx),
                ),
            )
        } else {
            row.child("Strict row widths")
        };
        row.child(
            self.jump_action(Button::new("table-parse")
                .small()
                .label("Parse / Refresh")
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.apply(basis, Action::Parse, window, cx)
                })), "table-parse".into(), "Parse / Refresh", Action::Parse, cx),
        )
        .into_any_element()
    }

    #[inline(never)]
    fn summary(
        &self,
        s: &TableSessionSnapshot,
        basis: Basis,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div().flex().flex_col().gap_1();
        if let Some(TableObjectShapeAvailability::Unavailable(reason)) = json_object_availability(s) {
            body = body.child(format!("JSON Objects unavailable: {}. Arrays remain available.", fallback_reason_text(reason)));
        }
        if self.json_shape == TableJsonShape::Auto
            && let Some((_, _, receipt)) = &self.pending_overwrite
            && let TableExportPayload::Json(json) = receipt.payload.as_ref()
            && let Some(reason) = json.fallback_reason
        {
            body = body.child(format!("JSON Auto used arrays: {}.", fallback_reason_text(reason)));
        }
        if let Some(doc) = &s.document {
            let delim = match doc.delimiter() {
                TableDelimiter::Comma => "comma-delimited",
                TableDelimiter::Tab => "tab-delimited",
            };
            let width = match doc.options().row_width {
                RowWidthPolicy::Lenient => "lenient",
                RowWidthPolicy::Strict => "strict",
            };
            let headers = doc.options().has_header;
            if !s.accepted_options_are_current() {
                body = body.child(format!("Showing the last successful parse ({delim}, headers {}, {width} row widths); the current source/settings have not parsed successfully.", if headers { "on" } else { "off" }));
            }
            body = body.child(format!(
                "Loaded: {} rows × {} columns · {delim}  {} header · {width} widths",
                doc.rows().len(),
                doc.column_count(),
                if headers { "Has" } else { "No" }
            ));
            let omitted = doc.omitted_diagnostic_count();
            if !doc.diagnostics().is_empty() || omitted > 0 {
                let extra = if omitted > 0 {
                    format!(" + {omitted} omitted")
                } else {
                    String::new()
                };
                body = body.child(
                    div().flex().child(
                        self.jump_action(Button::new("table-diagnostics")
                            .small()
                            .text()
                            .label(format!(
                                "{} Parse diagnostics ({}{extra})",
                                if self.diagnostics { "▼" } else { "▶" },
                                doc.diagnostics().len()
                            ))
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.apply(basis, Action::Diagnostics, window, cx)
                            })), "table-diagnostics".into(), "Parse diagnostics", Action::Diagnostics, cx),
                    ),
                );
                if self.diagnostics {
                    body = body.child(
                        div()
                            .id("table-warnings")
                            .max_h(px(120.))
                            .overflow_y_scroll()
                            .children(
                                doc.diagnostics()
                                    .iter()
                                    .map(|warning| div().child(warning_text(warning))),
                            ),
                    );
                }
            }
        }
        match &s.parse_state {
            TableParseState::Pending(_) => body = body.child("Parsing the current source…"),
            TableParseState::Failed { error, .. } => body = body.child(error.to_string()),
            _ => {}
        }
        match &s.projection_state {
            TableProjectionState::Failed { error, .. } => body = body.child(error.to_string()),
            TableProjectionState::ResourceFailed { message, .. }
                if s.message.as_ref() != Some(message) =>
            {
                body = body.child(message.clone());
            }
            _ => {}
        }
        if let Some(message) = &s.message {
            body = body.child(message.clone());
        }
        body.into_any_element()
    }

    #[inline(never)]
    fn source_panel(&self, e: &Editors, s: &TableSessionSnapshot, cx: &App) -> AnyElement {
        let panel = div().flex().flex_col().gap_1().w_full().min_w_0()
            .border_t_1().border_color(cx.theme().border).pt_1();
        if let Some(progress) = &s.file_scan_progress {
            let preview = progress.preview().as_ref();
            return panel.child("Large file source is read-only. Only bounded preview rows and the current result page are retained.")
                .child(format!(
                    "Large-file validation: {} records checked; {} columns currently identified. The preview is provisional until validation completes.",
                    progress.validated_rows(), progress.schema_columns(),
                ))
                .children(preview.rows().iter().take(3).map(|row| {
                    let cells = preview.source_columns().iter().map(|&column|
                        row.cell_for_source_column(preview, column).unwrap_or(""));
                    div().font_family("Consolas").child(scan_preview_row(row.id().ordinal(), cells))
                })).into_any_element();
        }
        if let Some((totals, path)) = accepted_file_details(s) {
            return panel.child("Large file source is read-only. The validated source stays on disk and results load one page at a time.")
                .child(totals)
                .when_some(path, |panel, path| panel.child(div().font_family("Consolas").child(path)))
                .into_any_element();
        }
        let panel = panel.child("Source (UTF-8; parsing is explicit)");
        if !s.source_is_editable() {
            return panel.child(format!(
                "{} bytes retained; inline editing is limited to {} bytes and {} lines. Use Paste Text or Open File to replace it.",
                s.source.len(), multi_launcher::table_utility_session::TABLE_INLINE_EDIT_MAX_BYTES,
                multi_launcher::table_utility_session::TABLE_INLINE_EDIT_MAX_LINES,
            ))
                .child(div().id("table-large-source-preview").max_h(px(112.)).overflow_scroll()
                    .font_family("Consolas").whitespace_normal()
                    .child(bounded_cell_preview(&s.source, SOURCE_PREVIEW_CHARS)))
                .into_any_element();
        }
        let locked = s.reading_source || self.admission.is_fenced();
        let editor = Textarea::new(&e.source).h_full().readonly(locked).aria_label("Source");
        let editor = if locked { editor.into_any_element() } else { self.jump.wrap_source(editor, cx) };
        panel.child(div().w_full().min_w_0().h(px(106.)).child(editor)).into_any_element()
    }

    #[inline(never)]
    fn grid(&self, s: &TableSessionSnapshot, basis: Basis, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        if let Some(source) = s.accepted_source.as_ref().and_then(|source| source.file_source()) {
            let mut body = div().flex().flex_col().gap_1();
            let Some(page) = s.file_page.as_ref() else { return body.child("Loading file page…").into_any_element(); };
            if page.source_id() != source.id() {
                return body.child("The displayed page belongs to an older source and is being replaced.").into_any_element();
            }
            let start = page.start_row();
            let next = page.next_row();
            let selected = s.file_row_selection.as_ref().map_or(0, |selection| selection.selected_count());
            body = body.child(format!(
                "{} validated rows · {} selected · {} columns · {} bytes",
                source.row_count(), selected, source.column_count(), source.byte_count(),
            )).child("File-backed browsing keeps one bounded result page.");
            let mut navigation = div().flex().gap_2();
            for (direction, name, label) in [
                (FilePageMove::First, "file-first", "First"),
                (FilePageMove::Previous, "file-prev", "Previous page"),
                (FilePageMove::Next, "file-next", "Next page"),
                (FilePageMove::Last, "file-last", "Last"),
            ] {
                let enabled = !s.file_page_pending
                    && file_page_target(direction, start, next, source.row_count(), &self.file_history).is_some();
                let button = Button::new(SharedString::from(name)).small().label(label).disabled(!enabled)
                    .on_click(cx.listener(move |view, _, window, cx| view.apply(basis, Action::FilePage(direction), window, cx)));
                navigation = navigation.child(if enabled {
                    self.jump_action(button, name.into(), label, Action::FilePage(direction), cx)
                } else { button.into_any_element() });
            }
            body = body.child(navigation);
            if s.file_page_pending {
                body = body.child(format!("Loading page starting at row {}…", s.file_page_start.saturating_add(1)));
            } else {
                let first = if page.rows().is_empty() { 0 } else { start.saturating_add(1) };
                body = body.child(format!("Rows {}-{} of {} · {:?}", first, next, source.row_count(), page.stop()));
            }
            body = body.child(format!(
                "Columns included in result pages ({}/{})", s.selected_columns.len(), source.column_count(),
            ));
            let column_count = source.column_count();
            let visible = file_schema_window(column_count, -self.file_columns_scroll.offset().y.as_f32());
            let mut column_rows = div().flex().flex_col().flex_shrink_0().w_full().pr(px(18.)).child(file_schema_space(visible.start));
            for column in visible.clone() {
                let label = format!("{column}: {}", file_column_label(source.headers(), column));
                column_rows = column_rows.child(div().h(px(FILE_SCHEMA_ROW_HEIGHT)).flex_shrink_0().flex().items_center()
                    .child(check_with_label(cx.entity().downgrade(), &self.jump, cx, basis,
                        format!("table-file-column-{column}"), label, s.selected_columns.contains(&column),
                        true, true, move |selected| Action::Column(column, selected))));
            }
            column_rows = column_rows.child(file_schema_space(column_count - visible.end));
            let columns = div().id("table-file-columns").w_full().min_w_0().max_h(px(FILE_SCHEMA_VIEWPORT))
                .overflow_y_scroll().lock_scroll_axis().track_scroll(&self.file_columns_scroll)
                .child(column_rows).vertical_scrollbar(&self.file_columns_scroll);
            body = body.child(columns);
            let source_columns = page.source_columns();
            // Reading the tracked offset makes the rendered column window follow horizontal scrolling.
            let grid_width = self.file_grid_scroll.bounds().size.width.as_f32();
            // The window width also covers a wider pane on its first layout or after resizing.
            let viewport = grid_width.max(window.viewport_size().width.as_f32());
            let visible = file_column_window(source_columns.len(),
                -self.file_grid_scroll.offset().x.as_f32(), viewport);
            let mut header = div().flex().items_center().h(px(32.)).flex_shrink_0()
                .child(div().w(px(FILE_ROW_HEADER_WIDTH)).flex_shrink_0().child("Row"))
                .child(file_column_space(visible.start));
            for &column in &source_columns[visible.clone()] {
                header = header.child(file_grid_cell(file_column_label(source.headers(), column)));
            }
            header = header.child(file_column_space(source_columns.len() - visible.end));
            let mut rows = div().id("table-file-page").max_h(px(350.)).overflow_y_scroll().lock_scroll_axis()
                .flex().flex_col().w_full();
            for (index, row) in page.rows().iter().enumerate() {
                let id = row.id();
                let identity = FilePageIdentity((*page).clone());
                let mut cells = div().flex().items_center().h(px(28.)).flex_shrink_0().w_full()
                    .child(div().w(px(FILE_ROW_HEADER_WIDTH)).flex_shrink_0().overflow_hidden().child(check_with_label(
                        cx.entity().downgrade(), &self.jump, cx, basis,
                        format!("table-file-row-{}", start + index as u64),
                        format!("Row {}", start + index as u64 + 1),
                        s.file_row_selection.as_ref().is_some_and(|selection| selection.is_selected(id)),
                        !s.file_page_pending,
                        true,
                        move |selected| Action::FileRow(identity.clone(), id, selected),
                    )))
                    .child(file_column_space(visible.start));
                for projected in visible.clone() {
                    // Projected cells and source_columns share the same ordering.
                    let cell = row.cells().get(projected).map(String::as_str).unwrap_or("");
                    cells = cells.child(file_grid_cell(bounded_cell_preview(cell, 128)));
                }
                cells = cells.child(file_column_space(source_columns.len() - visible.end));
                rows = rows.child(cells);
            }
            let width = FILE_ROW_HEADER_WIDTH + source_columns.len() as f32 * FILE_COLUMN_WIDTH;
            let grid = div().id("table-file-horizontal").w_full().min_w_0()
                .max_w(px(FILE_ROW_HEADER_WIDTH + FILE_COLUMN_WIDTH * FILE_COLUMN_WINDOW_LIMIT)).overflow_x_scroll().lock_scroll_axis()
                .track_scroll(&self.file_grid_scroll)
                .child(div().w(px(width)).flex_shrink_0().flex().flex_col().child(header).child(rows))
                .horizontal_scrollbar(&self.file_grid_scroll);
            return body.child(grid).into_any_element();
        }
        let (Some(doc), Some(projection)) = (&s.document, &s.projection) else {
            return div()
                .child(if s.document.is_some() {
                    "Building the current result view…"
                } else {
                    "No parsed table is available yet."
                })
                .into_any_element();
        };
        let mut body = div().flex().flex_col().gap_1();
        if s.projection_state != TableProjectionState::Ready(s.view_revision) {
            body = body.child(
                "The rows below are the last completed view; the current projection is updating.",
            );
        }
        let count = projection.visible_rows().len();
        let columns = doc.column_count();

        let mut header = div()
            .flex()
            .items_center()
            .h(px(32.))
            .child(div().w(px(36.)).child("Row"));
        for column in 0..columns {
            let label = doc
                .headers()
                .and_then(|headers| headers.get(column))
                .and_then(Option::as_deref)
                .filter(|name| !name.is_empty())
                .map(|name| bounded_cell_preview(name, 64))
                .unwrap_or_else(|| format!("Column {}", column + 1));
            let mark = match self
                .session
                .view_options()
                .sort
                .filter(|sort| sort.column == column)
            {
                Some(sort) if sort.direction == TableSortDirection::Ascending => " ▲",
                Some(_) => " ▼",
                None => "",
            };
            let button = Button::new(SharedString::from(format!("table-sort-{column}")))
                .small()
                .w(px(148.))
                .overflow_hidden()
                .label(format!("{label}{mark}"))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.apply(basis, Action::Sort(column), window, cx)
                }));
            header = header.child(
                div()
                    .w(px(188.))
                    .flex()
                    .items_center()
                    .gap_2()
                .child(self.jump_action(button, format!("table-sort-{column}"), &label, Action::Sort(column), cx))
                    .child(check(
                        cx.entity().downgrade(), &self.jump, cx,
                        basis,
                        format!("table-column-{column}"),
                        format!("Include {label} in selected-column output"),
                        s.selected_columns.contains(&column),
                        move |selected| Action::Column(column, selected),
                    )),
            );
        }
        let owner = cx.entity().downgrade();
        let row_owner = owner.clone();
        let rows = projection.clone();
        let document = doc.clone();
        let selected = s.selected_rows.clone();
        let list =
            gpui_kit::uniform_list("table-results", count, move |range, _, app| {
                range
                    .filter_map(|index| {
                        let entity = row_owner.upgrade()?;
                        let id = *rows.visible_rows().get(index)?;
                        let checked = selected
                            .as_ref()
                            .is_none_or(|selection| selection.contains(&id));
                        let mut row = div().flex().items_center().h(px(32.)).w_full().child(
                            div().w(px(36.)).child(check(
                                owner.clone(), &entity.read(app).jump, app,
                                basis,
                                format!("table-row-{}", id.source_index()),
                                format!("Select displayed row {}", index + 1),
                                checked,
                                move |value| Action::Row(id, value),
                            )),
                        );
                        for column in 0..columns {
                            row =
                                row.child(div().w(px(188.)).text_center().truncate().child(
                                    document.bounded_preview(id, column).unwrap_or_default(),
                                ));
                        }
                        Some(row.into_any_element())
                    })
                    .collect::<Vec<_>>()
            })
            .h(px(count.min(10) as f32 * 32.))
            .w_full();
        body.child(format!(
            "{count} visible rows · {} selected · {columns} columns available",
            s.selected_visible_row_count
        ))
        .child(
            div()
                .id("table-horizontal")
                .w_full()
                .overflow_x_scrollbar()
                .child(
                    div()
                        .w(px(36. + columns as f32 * 188.))
                        .flex_shrink_0()
                        .child(header)
                        .child(list),
                ),
        )
        .into_any_element()
    }
}

fn source_display_replacement(editor: &str, source: &str, editable: bool) -> Option<String> {
    let display = if editable { source } else { "" };
    (editor != display).then(|| display.to_owned())
}

fn source_editor_visible(snapshot: &TableSessionSnapshot) -> bool {
    snapshot.file_scan_progress.is_none()
        && !file_backed(snapshot)
        && snapshot.source_is_editable()
}

fn file_backed(snapshot: &TableSessionSnapshot) -> bool {
    snapshot.accepted_source.as_ref().and_then(|source| source.file_source()).is_some()
}

fn source_focus_handoff_required(visible: bool, focused: bool, composing: bool) -> bool {
    !visible && focused && !composing
}

impl Render for TableUtilityView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.retire_stale_file_intents();
        let display_revision = self.session.snapshot().source_display_revision;
        if let Some(e) = &mut self.editors {
            if e.display_revision != display_revision {
                e.display_revision = display_revision;
                // Accepted inline edits advance the display revision too. Replacing
                // identical text would reset the editor's caret on every keystroke.
                let replacement = source_display_replacement(
                    e.source.read(cx).value().as_str(),
                    self.session.source(),
                    self.session.snapshot().source_is_editable(),
                );
                if let Some(source) = replacement {
                    e.source.update(cx, |editor, cx| editor.set_value(source, window, cx));
                }
                let delimiter = Setting::Delimiter(self.session.parse_options().delimiter);
                e.delimiter.update(cx, |editor, cx| editor.set_selected_value(&delimiter, window, cx));
            }
        }
        let Some(e) = &self.editors else {
            return div().into_any_element();
        };
        if !e.receipt.is_current() || e.host != window.window_handle().window_id() {
            return div().into_any_element();
        }
        let s = self.session.snapshot();
        let lifetime = s.lifetime;
        let receipt = e.receipt.clone();
        let composing = self.composing(cx);
        if self.pending_overwrite.is_none() && (source_focus_handoff_required(source_editor_visible(&s), e.source.focus_handle(cx).is_focused(window), composing)
            || source_focus_handoff_required(!file_backed(&s), e.filter.focus_handle(cx).is_focused(window), composing))
        {
            let view = cx.weak_entity();
            let presentation = Presentation::capture(&receipt);
            window.defer(cx, move |window, app| {
                let _ = view.update(app, |view, cx| view.handoff_hidden_input_focus(presentation, false, window, cx));
            });
        }
        let basis = Basis::capture(&s, &receipt);
        let jump_scope = super::table_jump::Scope { basis, overwrite: self.pending_overwrite.as_ref().map(|(_, _, receipt)| receipt.operation), page: s.file_page.as_ref().map(|page| page.start_row()), blocked: self.saving || self.active_picker.is_some() || self.picker.is_some() || self.pending_save.is_some() };
        self.jump.begin(jump_scope);
        let jump_publisher = self.jump.draft.clone().map(|draft| {
            let mount = receipt.clone();
            let host = e.host;
            self.jump.core.publish(draft, cx, move |view: &mut TableUtilityView, frame, window, cx, geometry_changed| {
                if !mount.is_current() || !view.editors.as_ref().is_some_and(|editors|
                    editors.receipt.matches(&mount) && editors.host == host
                        && host == window.window_handle().window_id()
                        && Basis::capture(&view.session.snapshot(), &editors.receipt) == basis)
                    || view.jump.scope != Some(jump_scope)
                { return; }
                if view.admission.is_fenced() || !view.owns_focus(window, cx) || !window.is_window_active() {
                    let changed = view.jump.core.controller.is_active() || !view.jump.core.controller.held_owned_vkeys.is_empty();
                    view.return_jump_keys(cx);
                    if changed { cx.notify(); }
                    return;
                }
                let retired = view.jump.core.controller.reconcile_frame(Some(frame));
                if retired || (geometry_changed && view.jump.core.controller.is_active() && frame.matches_active_session) {
                    cx.notify();
                }
            })
        });
        let presentation = basis.presentation;
        if let Some(request) = self.overwrite_focus_request {
            if !self.owns_focus(window, cx) && !self.saving {
                // A different utility acquired focus while the save was running.
                self.overwrite_focus_request = None;
            } else {
                let view = cx.weak_entity();
                window.defer(cx, move |window, app| {
                    let _ = view.update(app, |view, cx| view.finish_overwrite_focus(request, presentation, window, cx));
                });
            }
        }
        if self.pending_overwrite.is_some() {
            return div().id("table-body").size_full().min_h(px(0.))
                .when(self.popout, |element| element.track_focus(&self.focus).key_context("TableUtilityPane"))
                .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                    if view.handle_close_key(event, window, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                    }
                }))
                .child(self.overwrite_panel(cx))
                .children(jump_publisher)
                .into_any_element();
        }
        let border = cx.theme().border;
        let mode = match s.projection.as_ref().and_then(|p| p.effective_sort_mode()) {
            Some(EffectiveSortMode::Numeric) => "AutoNumeric: numeric values",
            Some(EffectiveSortMode::Lexical) => "Sort values lexically",
            None => "Unsorted",
        };
        let (source_controls, output_controls) = self.source_and_output_controls(&s, basis, cx);
        let mut body = div()
            .flex()
            .flex_col()
            .w_full()
            .gap_1()
            .p_2()
            .text_sm()
            .when(self.popout, |element| element.track_focus(&self.focus).key_context("TableUtilityPane"))
            .child(Button::new("table-utility-popout").small().label(if self.popout { "Dock" } else { "Pop Out" })
                .disabled(!self.rehost_ready()).on_click(cx.listener(|view, _, window, cx| view.request_rehost(window, cx))))
            .child(if self.profile.is_csv() {
                "CSV profile · comma/tab delimiter · strict rows · 16 MiB input limit"
            } else {
                "Table profile · Auto delimiter · lenient rows"
            })
            .child(self.controls(e, &s, basis, cx))
            .child(source_controls)
            .child(self.summary(&s, basis, cx))
            .child(self.source_panel(e, &s, cx))
            .when(!file_backed(&s), |body| body.child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .border_t_1()
                    .border_color(border)
                    .pt_2()
                    .child("Filter visible rows:")
                    .child(
                        div().w(px(240.)).max_w_full().child(
                            self.jump.wrap(Input::new(&e.filter)
                                .small()
                                .disabled(self.admission.is_fenced())
                                .aria_label("Filter visible rows"), "filter".into(), "Filter", super::table_jump::Target::Filter, 1, cx),
                        ),
                    )
                    .child(mode),
            ))
            .child(self.grid(&s, basis, window, cx))
            .child(output_controls)
            .child(
                div().flex().border_t_1().border_color(border).pt_2().child(
                    self.jump.wrap(Button::new("table-close")
                        .small()
                        .label("Close")
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.current(presentation, window, cx)
                                && view.session.lifetime() == lifetime
                            {
                                view.request_close(window, cx);
                            }
                        })), "close".into(), "Close", super::table_jump::Target::Close, 999, cx),
                ),
            )
            .child(if file_backed(&s) {
                "File-backed mode supports bounded page browsing and row/column selection; filtering, sorting, and full-file export are unavailable.".to_owned()
            } else {
                format!("Output selection: {} visible rows × {} columns.", s.selected_visible_row_count, s.selected_columns.len())
            });
        if !file_backed(&s) && (s.selected_visible_row_count == 0 || s.selected_columns.is_empty()) {
            body = body
                .child("Select at least one visible row and one column to copy or save output.");
        }
        div()
            .id("table-body")
            .size_full()
            .min_h(px(0.))
            .overflow_y_scrollbar()
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if view.handle_close_key(event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .child(body)
            .children(jump_publisher)
            .into_any_element()
    }
}

fn warning_text(warning: &TableWarning) -> String {
    match warning {
        TableWarning::ShortRowPadded {
            record,
            actual_columns,
            padded_columns,
        } => {
            format!("Record {record} had {actual_columns} fields; padded {padded_columns} fields.")
        }
        TableWarning::SchemaWidened {
            record,
            previous_columns,
            new_columns,
        } => format!(
            "Record {record} widened the table from {previous_columns} to {new_columns} columns."
        ),
        TableWarning::HeaderLabelsMissing {
            first_column,
            count,
        } => format!(
            "{} header label(s) are missing, starting at column {}.",
            count,
            first_column + 1
        ),
        TableWarning::EmptyHeader { column } => {
            format!("Header for column {} is empty.", column + 1)
        }
        TableWarning::DuplicateHeader {
            column,
            first_column,
        } => format!(
            "Header for column {} duplicates column {}.",
            column + 1,
            first_column + 1
        ),
        TableWarning::AdditionalWarningsOmitted { count } => {
            format!("{count} additional diagnostics were omitted.")
        }
    }
}

pub(super) const FLOATING_KEY: FloatingWindowKey = FloatingWindowKey::TableUtility;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 1180.,
    height: 760.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 600.,
    height: 420.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 3840.,
    height: 2160.,
};

pub(super) fn current_profile(
    provider: &str,
    query: &str,
    action: &multi_launcher::actions::Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> Option<TableUtilityProfile> {
    let Command::TableUtility(TableUtilityCommand::Open { profile }) = parse_action(action).ok()?
    else {
        return None;
    };
    let plugin: &dyn Plugin = match profile {
        TableUtilityProfile::Table => &TableUtilityPlugin,
        TableUtilityProfile::Csv => &CsvPlugin,
    };
    if provider != plugin.name() || action.args.is_some() {
        return None;
    }
    search_providers::search_routed([plugin], query, enabled, capabilities)
        .into_iter()
        .any(|(name, row)| name == provider && row == *action)
        .then_some(profile)
}

pub(super) fn current_activation(
    origin: LauncherResultActivationOrigin,
    source: ActivationSource,
    query: &str,
    result: &LauncherSearchResult,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> Option<TableUtilityProfile> {
    if !matches!(
        (origin, source),
        (
            LauncherResultActivationOrigin::DeferredSearchEnter,
            ActivationSource::Enter
        ) | (
            LauncherResultActivationOrigin::ResultWidget,
            ActivationSource::Click | ActivationSource::Enter
        ) | (
            LauncherResultActivationOrigin::DashboardQuickTool,
            ActivationSource::Dashboard
        )
    ) {
        return None;
    }
    let LauncherResultOrigin::Provider(provider) = &result.origin else {
        return None;
    };
    current_profile(provider, query, &result.action, enabled, capabilities)
}

pub(super) struct SearchOpen {
    pub(super) generation: u64,
    pub(super) index: usize,
    pub(super) command_epoch: u64,
    pub(super) query: String,
    pub(super) row: LauncherSearchResult,
    pub(super) profile: TableUtilityProfile,
    pub(super) origin: LauncherResultActivationOrigin,
    pub(super) source: ActivationSource,
}

impl SearchOpen {
    fn matches(
        &self,
        results: &LauncherSearchResults,
        query: &str,
        command_epoch: u64,
        pending: Option<&str>,
        enabled: Option<&HashSet<String>>,
        capabilities: Option<&HashMap<String, Vec<String>>>,
    ) -> bool {
        self.command_epoch == command_epoch
            && self.query == query
            && (self.origin != LauncherResultActivationOrigin::DashboardQuickTool || pending.is_none())
            && matches!(&self.row.origin, LauncherResultOrigin::Provider(name) if pending != Some(name.as_str()))
            && results.resolve_result(self.generation, self.index, query).as_ref() == Some(&self.row)
            && current_activation(self.origin, self.source, query, &self.row, enabled, capabilities) == Some(self.profile)
    }

    fn current(&self, root: &RootWindow, cx: &App) -> bool {
        self.matches(
            &root.launcher_results,
            root.query.read(cx).value().as_str(),
            root.search_command_epoch,
            root.plugin_membership_pending.map(|plugin| plugin.id()),
            root.enabled_plugins.as_ref(),
            root.enabled_capabilities.as_ref(),
        )
    }
}

fn mount_identity(receipt: &MountReceipt) -> MountIdentity {
    MountIdentity {
        generation: receipt.generation(),
        session_epoch: receipt.owner_identity(),
    }
}

impl TableUtilityView {
    pub(super) fn mount(&self) -> Option<MountIdentity> {
        self.editors
            .as_ref()
            .filter(|e| e.receipt.is_current())
            .map(|e| mount_identity(&e.receipt))
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.is_open()
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    pub(super) fn shutdown(&mut self) {
        self.jump.retire();
        self._jump_observers = None;
        self.owner.retire();
        self.editors = None;
        self.wake.close();
        self.session.shutdown();
    }
}

impl utility_host::HostedUtility for TableUtilityView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::TableUtility;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "table-utility";
    const TITLE: &'static str = "Table Utility";
    const INITIAL: (f32, f32) = (1180., 760.);
    const MINIMUM: (f32, f32) = (600., 420.);
    fn popup_title(&self) -> SharedString { self.title().into() }
    fn workspace(root: &RootWindow) -> Option<Entity<Self>> { root.table_utility_view.clone() }
    fn popup(root: &RootWindow) -> Option<&utility_mount::UtilityPopup> { root.table_utility_popup.as_ref() }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<utility_mount::UtilityPopup> { &mut root.table_utility_popup }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> { &mut root.table_utility_retiring }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) { root.drain_host_geometry::<Self>(cx, detach); }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.reattach_host_geometry::<Self>(cx); }
    fn size_error(_: &mut RootWindow, message: Option<String>, _: &mut Context<RootWindow>) {
        if let Some(message) = message { tracing::warn!(%message); }
    }
    fn remember(root: &mut RootWindow, mode: multi_launcher::settings::RememberedPresentation, cx: &mut Context<RootWindow>) {
        if mode == multi_launcher::settings::RememberedPresentation::Popout { root.floating_workspace.unmount(FLOATING_KEY); }
        else { root.sync_table_utility_mount(cx); }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(root: &mut RootWindow, destination: &MountReceipt, cx: &mut Context<RootWindow>) -> bool {
        root.table_utility_view.as_ref().is_some_and(|view| view.read(cx).editors.as_ref().is_some_and(|e| e.receipt.matches(destination)))
            && root.sync_table_utility_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.floating_workspace.unmount(FLOATING_KEY); cx.notify(); }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) { root.sync_table_utility_mount(cx); cx.notify(); }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.table_utility_view.clone() { view.update(cx, |view, cx| view.close(cx)); }
        if let Some(popup) = root.table_utility_popup.take() {
            root.table_utility_retiring.push(RetiringHashWindow { window: popup.window, native_window: popup.native });
        }
        root.floating_workspace.unmount(FLOATING_KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> { self.root.clone() }
    fn open(&self) -> bool { self.is_open() }
    fn rehosting(&self) -> bool { self.rehosting }
    fn transfer_requires_activation(&self) -> bool { true }
    fn transfer_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.transfer_source.is_some_and(|(host, gesture, popout)| {
            !modal && !self.composing(cx) && !window.has_active_prompt() && host == window.window_handle().window_id()
                && checked_native_window(window).ok().flatten() == Some(gesture.source)
                && current_foreground_identity() == Some(gesture.source.identity)
                && json_utility::native_host_current(&root.root_visibility, gesture.visibility_revision, Some(gesture.source), popout)
                && !root.restart_admission.is_fenced()
        })
    }
    fn transfer_commit_current(&self, root: &RootWindow, _: &App) -> bool {
        self.popout && self.rehosting && self.editors.as_ref().is_some_and(|e| {
            e.receipt.is_current() && root.table_utility_popup.as_ref().is_some_and(|popup| popup.window.window_id() == e.host && popup.native == self.native)
        }) && self.native.is_some_and(|native| native_window_is_valid(native) && current_foreground_identity() == Some(native.identity))
    }
    fn close_blocked(&self, cx: &App) -> bool { self.busy() || self.composing(cx) }
    fn close_observer_current(root: &RootWindow, id: WindowId, native: Option<NativeWindow>, cx: &App) -> bool {
        root.table_utility_view.as_ref().is_some_and(|view| view.read(cx).is_mounted_in(id, true))
            && root.table_utility_popup.as_ref().is_some_and(|popup| popup.window.window_id() == id && popup.native == native)
    }
    fn popout(&self) -> bool { self.popout }
    fn fenced(&self) -> bool { self.admission.is_fenced() || self.root.upgrade().is_none() }
    fn receipt(&self) -> MountReceipt { self.editors.as_ref().expect("hosted table has a mount").receipt.clone() }
    fn mounted(&self, id: WindowId, popout: bool) -> bool { self.is_mounted_in(id, popout) }
    fn replace(&mut self, _: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) { self.replace_host(native, window, cx); }
    fn set_popout(&mut self, value: bool) { self.popout = value; }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value { self.transfer_source = None; self.wake.notify(); }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) { if let Some(value) = value { self.session.set_message(value); } }
    fn set_geometry_error(&mut self, value: Option<String>) { if let Some(value) = value { self.session.set_message(value); } }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_source(window, cx); }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_source(window, cx); }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) { self.focus_source(window, cx); }
    fn shutdown(&mut self, cx: &mut Context<Self>) { TableUtilityView::shutdown(self); self.return_jump_keys(cx); }
    fn pinned(_: &RootWindow) -> bool { false }
}

fn dock_focus_allowed(rehosting: bool, prompt: bool) -> bool {
    rehosting && !prompt
}

fn dock_destination_matches(
    requested: &MountReceipt,
    mounted: &MountReceipt,
    host: WindowId,
    destination: WindowId,
    popout: bool,
) -> bool {
    !popout && host == destination && requested.matches(mounted) && requested.is_current()
}

impl TableUtilityView {
    pub(super) fn focus_dock_anchor(
        &self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !dock_focus_allowed(self.rehosting, window.has_active_prompt())
            || !self.editors.as_ref().is_some_and(|e| dock_destination_matches(
                receipt, &e.receipt, e.host, window.window_handle().window_id(), self.popout,
            ))
        {
            return false;
        }
        // The source popup remains installed until acknowledgement, and the
        // attached editor descendants may not have painted yet.
        self.focus.focus(window, cx);
        self.dock_anchor_is_focused(window)
    }

    pub(super) fn dock_anchor_is_focused(&self, window: &Window) -> bool {
        dock_focus_allowed(self.rehosting, window.has_active_prompt()) && self.focus.is_focused(window)
    }

    pub(super) fn receipt(&self) -> MountReceipt {
        self.editors.as_ref().expect("hosted table has a mount").receipt.clone()
    }

    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.popout == popout && self.editors.as_ref().is_some_and(|e| e.host == id && e.receipt.is_current())
    }
}

impl RootWindow {
    pub(super) fn blocks_table_utility_root_close(&self, cx: &App) -> bool {
        self.table_utility_view.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.busy() || view.composing(cx)
        }) || self.table_utility_retiring.iter().any(|window| window.native_window.is_none_or(native_window_is_valid))
    }

    pub(super) fn sync_table_utility_mount(&mut self, cx: &mut Context<Self>) -> Option<MountIdentity> {
        let view = self.table_utility_view.as_ref()?.read(cx);
        if view.popout { return None; }
        let mount = view.mount()?;
        if !self.floating_workspace.is_mounted(FLOATING_KEY, mount) {
            self.floating_workspace.mount_at_initial_position(FLOATING_KEY, mount, Some((16., 16.)));
        }
        Some(mount)
    }
    pub(super) fn open_table_utility(
        &mut self,
        profile: TableUtilityProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.open_table_utility_if(profile, window, cx, |_, _| true)
    }

    pub(super) fn open_table_search(
        &mut self,
        request: SearchOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.open_table_utility_if(request.profile, window, cx, move |root, cx| request.current(root, cx))
    }

    fn open_table_utility_if(
        &mut self,
        profile: TableUtilityProfile,
        window: &mut Window,
        cx: &mut Context<Self>,
        origin_current: impl Fn(&RootWindow, &App) -> bool + 'static,
    ) -> Result<(), String> {
        if !origin_current(self, cx)
            || !self.floating_workspace_host_is_current()
            || self
                .root_window
                .is_none_or(|root| root.window_id() != window.window_handle().window_id())
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return Ok(());
        }
        let Some(_permit) = self.restart_admission.admit() else {
            return Ok(());
        };
        if self.table_utility_popup.is_some() {
            self.reveal_hosted_popup_if::<TableUtilityView>(window, cx, origin_current, move |view, window, cx| {
                view.change_profile(profile, window, cx);
                view.focus_source(window, cx);
            });
            return Ok(());
        }
        let fresh = self.table_utility_view.as_ref().is_none_or(|view| !view.read(cx).is_open());
        let view = if let Some(view) = &self.table_utility_view {
            if view.read(cx).is_open() && (!view.read(cx).rehost_ready() || view.read(cx).composing(cx)) {
                return Ok(());
            }
            view.clone()
        } else {
            let root = cx.weak_entity();
            let view = cx.new(|cx| {
                TableUtilityView::new(
                    window,
                    cx,
                    root,
                    self.restart_admission.clone(),
                    self.table_resources.to_policy(),
                    self.activity_center.clone(),
                    self.search_jump_mode.fresh(),
                )
            });
            self.table_utility_view = Some(view.clone());
            view
        };
        let receipt = view.update(cx, |view, cx| view.open(profile, window, cx))?;
        let mount = mount_identity(&receipt);
        self.floating_workspace
            .mount_at_initial_position(FLOATING_KEY, mount, Some((16., 16.)));
        self.floating_workspace.raise(FLOATING_KEY);
        view.update(cx, |view, cx| view.focus_source(window, cx));
        let prefers_popup = UtilityToolKey::parse("table-utility").ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout));
        if fresh && prefers_popup {
            let weak = view.downgrade();
            let root = cx.weak_entity();
            window.defer(cx, move |window, app| {
                if receipt.is_current() && root.upgrade().is_some_and(|root| origin_current(root.read(app), app)) {
                    let _ = weak.update(app, |view, cx| view.request_rehost(window, cx));
                }
            });
        }
        cx.notify();
        Ok(())
    }

    pub(super) fn focus_table_utility(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.table_utility_popup.is_some() {
            self.reveal_hosted_popup::<TableUtilityView>(window, cx);
            return;
        }
        if let Some(view) = &self.table_utility_view
            && !view.read(cx).owns_focus(window, cx)
        {
            view.update(cx, |view, cx| view.focus_source(window, cx));
        }
    }

    fn close_table_utility(
        &mut self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = &self.table_utility_view else {
            return false;
        };
        let (ready, popout, native) = {
            let state = view.read(cx);
            (state.rehost_ready() && !state.composing(cx)
                && state.editors.as_ref().is_some_and(|e| e.receipt.matches(receipt) && e.host == window.window_handle().window_id()),
             state.popout, state.native)
        };
        if !ready || !receipt.is_current()
            || !window.is_window_active() || window.has_active_prompt() || window.has_active_dialog(cx)
        { return false; }
        if popout {
            if !self.table_utility_popup.as_ref().is_some_and(|popup| popup.window.window_id() == window.window_handle().window_id() && popup.native == native)
                || native.is_none_or(|native| checked_native_window(window).ok().flatten() != Some(native)
                    || current_foreground_identity() != Some(native.identity))
            { return false; }
            self.drain_host_geometry::<TableUtilityView>(cx, false);
            window.remove_window();
            return true;
        }
        if !receipt.is_current()
            || !self.floating_workspace_host_is_current()
            || !self.floating_workspace_mount_is_current(FLOATING_KEY, mount_identity(receipt), cx)
            || !view.read(cx).editors.as_ref().is_some_and(|e| {
                e.receipt.matches(receipt) && e.host == window.window_handle().window_id()
            })
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return false;
        }
        view.update(cx, |view, cx| view.close(cx));
        self.floating_workspace.unmount(FLOATING_KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
        true
    }

    pub(super) fn handle_table_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        self.handle_table_close_key(window, cx, held, true)
    }

    fn handle_table_close_key(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
        escape: bool,
    ) -> bool {
        let Some(entity) = self.table_utility_view.clone() else {
            return false;
        };
        if !window.is_window_active() || window.has_active_dialog(cx)
            || self.action_sheet.is_some() || self.context_favorite_popup.is_some()
            || self.file_menu_open || self.settings_menu_open || self.help_menu_open
        {
            return false;
        }
        let view = entity.read(cx);
        let Some(e) = &view.editors else {
            return false;
        };
        let contexts = window.context_stack();
        if !view.owns_focus(window, cx) || view.admission.is_fenced()
            || !e.receipt.is_current() || e.host != window.window_handle().window_id()
            || e.source.read(cx).has_active_composition()
            || e.filter.read(cx).has_active_composition()
            || context_stack_has_primary(&contexts, "List")
            || context_stack_has_primary(&contexts, "PopupMenu")
            || context_stack_has_primary(&contexts, "Dialog")
            || context_stack_has_primary(&contexts, "AlertDialog")
            || window.has_active_prompt()
        {
            return false;
        }
        let receipt = e.receipt.clone();
        if table_close_key_is_initial(held, escape, self.pane_escape_latched) {
            match view.transfer_blockers().close_key_intent() {
                CloseKeyIntent::CancelOverwrite => {
                    let expected = view.pending_overwrite.as_ref().map(|(_, _, receipt)| receipt.operation);
                    let presentation = Presentation::capture(&receipt);
                    // The root owns this dispatch. Recheck the view after the root lease ends.
                    window.defer(cx, move |window, app| {
                        let _ = entity.update(app, |view, cx| {
                            let contexts = window.context_stack();
                            if view.owner_current(presentation, window, cx) && view.owns_focus(window, cx)
                                && !view.composing(cx)
                                && !context_stack_has_primary(&contexts, "List")
                                && !context_stack_has_primary(&contexts, "PopupMenu")
                                && let Some(operation) = expected
                            {
                                view.cancel_overwrite_from_key(operation, window, cx);
                            }
                        });
                    });
                }
                CloseKeyIntent::Close => {
                    if !self.close_table_utility(&receipt, window, cx) { return false; }
                }
                CloseKeyIntent::Blocked => {}
            }
            if escape { self.pane_escape_latched = true; }
        }
        window.prevent_default();
        true
    }
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let key = FLOATING_KEY;
    let view = root.table_utility_view.as_ref()?;
    let state = view.read(cx);
    let receipt = state.editors.as_ref()?.receipt.clone();
    let mount = state.mount()?;
    if !root.floating_workspace.is_mounted(key, mount) {
        return None;
    }
    let (_, _, preferred) = root.floating_workspace_size_policy(key, cx)?;
    let fitted =
        root.floating_workspace
            .fitted_rect(key, preferred, root.floating_move_viewport(key))?;
    let movement = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Move)?;
    let resize = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Resize)?;
    let focused = root.floating_workspace.focused_window() == Some(key);
    let title_text = state.title();
    let focus = state.focus.clone();
    let resize_focus = state.resize_focus.clone();
    let title_drag = div()
        .id("table-utility-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(title_text)
                .id("table-utility-title")
                .text_size(px(metrics.heading_text_size)),
        );
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(42.0))
        .items_center()
        .px_2()
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("table-utility-frame-close")
                .small()
                .ghost()
                .w(px(28.0))
                .h(px(28.0))
                .px_0()
                .label("×")
                .accessibility_label(format!("Close {title_text}"))
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root.floating_workspace_mount_is_current(key, mount, cx) {
                        root.close_table_utility(&receipt, window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("table-utility-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title_text}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("TableUtilityResize")
        .child(Label::new("↘"))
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
        }));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view.clone())
        .child(floating_workspace::pointer_region(
            resize_grip,
            resize,
            fitted,
            cx,
        ));
    Some(
        floating_workspace::floating_frame(
            "table-utility-frame".into(),
            title_text,
            fitted.relative_to(root.root_scroll.bounds().origin),
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .track_focus(&focus)
        .key_context("TableUtilityPane")
        // The attached frame owns focus after the source editor is hidden.
        .capture_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if !window.default_prevented() && event.keystroke.key == "w"
                && table_close_key(&event.keystroke.key, event.keystroke.modifiers)
                && root.floating_workspace_mount_is_current(key, mount, cx)
                && root.handle_table_close_key(window, cx, event.is_held, false)
            {
                window.prevent_default();
                cx.stop_propagation();
            }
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
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    key,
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
        Basis, ClipboardBackend, ClipboardError, MountOwner, TableExportKind, TableJsonShape,
        TableUtilityProfile, TableUtilitySession, copy_basis_current, paste_source, switch_profile,
        write_copy,
    };
    use std::sync::{Arc, mpsc};
    use std::time::Duration;

    #[::core::prelude::v1::test]
    fn file_grid_headers_follow_selected_source_columns() {
        use super::file_column_label;
        let headers = [Some("Name".to_owned()), None, Some("Price".to_owned()), Some(String::new())];
        let source_columns = [2, 0, 1, 3];
        let labels: Vec<_> = source_columns.iter().map(|&column| file_column_label(Some(&headers), column)).collect();
        assert_eq!(labels, ["Price", "Name", "Column 2", "Column 4"]);
        assert_eq!(file_column_label(None, 12), "Column 13");
        assert_eq!(file_column_label(Some(&headers), 99), "Column 100");
    }

    #[::core::prelude::v1::test]
    fn file_grid_virtual_window_tracks_scroll_and_clamps_after_shrinking() {
        use super::{file_column_window, file_grid_offset};
        assert_eq!(file_column_window(0, 100., 600.), 0..0);
        assert_eq!(file_column_window(1024, 0., 600.), 0..4);
        assert_eq!(file_column_window(1024, 1836., 600.), 8..14);
        assert_eq!(file_column_window(1024, f32::MAX, 600.), 1019..1024);
        assert_eq!(file_column_window(3, f32::MAX, 600.), 0..3);
        // The labeled row selector occupies 116 px alongside 180 px data cells.
        assert_eq!(file_grid_offset(2, 1836., 600.), 0.);
        assert_eq!(file_grid_offset(3, 1836., 600.), 56.);
        assert_eq!(file_grid_offset(5, 1836., 600.), 416.);
        assert_eq!(file_grid_offset(5, f32::NAN, 600.), 0.);
        let wide = file_column_window(1024, 50_000., f32::MAX);
        assert!(wide.len() <= 67);
    }

    #[::core::prelude::v1::test]
    fn file_schema_window_is_bounded_and_reaches_the_last_column() {
        use super::file_schema_window;
        assert_eq!(file_schema_window(0, 10.), 0..0);
        assert_eq!(file_schema_window(1024, 0.), 0..6);
        assert_eq!(file_schema_window(1024, 280.), 9..16);
        assert_eq!(file_schema_window(1024, f32::MAX), 1018..1024);
        assert_eq!(file_schema_window(2, 1000.), 0..2);
        assert_eq!(file_schema_window(1024, f32::NAN), 0..6);
        assert!(file_schema_window(1024, 1234.).len() <= 8);
    }

    #[::core::prelude::v1::test]
    fn table_close_keys_preserve_overwrite_and_busy_guards() {
        use super::{CloseKeyIntent, Modifiers, TransferBlockers, table_close_key, table_close_key_is_initial};
        let plain = Modifiers::default();
        let ctrl = Modifiers { control: true, ..plain };
        assert!(table_close_key("escape", plain));
        assert!(table_close_key("w", ctrl));
        assert!(!table_close_key("w", plain));
        assert!(!table_close_key("escape", ctrl));
        assert!(!table_close_key("w", Modifiers { shift: true, ..ctrl }));
        assert!(table_close_key_is_initial(false, false, true));
        assert!(!table_close_key_is_initial(true, false, false));
        assert!(!table_close_key_is_initial(false, true, true));
        let normal = TransferBlockers::default();
        assert_eq!(normal.close_key_intent(), CloseKeyIntent::Close);
        let overwrite = TransferBlockers { overwrite: true, ..normal };
        assert_eq!(overwrite.close_key_intent(), CloseKeyIntent::CancelOverwrite);
        for busy in [
            TransferBlockers { rehosting: true, ..overwrite },
            TransferBlockers { picking: true, ..overwrite },
            TransferBlockers { copying: true, ..overwrite },
            TransferBlockers { saving: true, ..overwrite },
        ] {
            assert_eq!(busy.close_key_intent(), CloseKeyIntent::Blocked);
        }
    }

    #[::core::prelude::v1::test]
    fn table_display_revision_preserves_inline_echo_and_applies_session_replacements() {
        use super::source_display_replacement;
        let typed = "789name,count";
        assert_eq!(source_display_replacement(typed, typed, true), None);
        assert_eq!(source_display_replacement(typed, "new,file", true).as_deref(), Some("new,file"));
        assert_eq!(source_display_replacement(typed, "large file", false).as_deref(), Some(""));
        assert_eq!(source_display_replacement("", "large file", false), None);
    }

    #[::core::prelude::v1::test]
    fn table_dock_anchor_requires_exact_live_attached_destination() {
        use super::{WindowId, dock_destination_matches, dock_focus_allowed};
        assert!(dock_focus_allowed(true, false));
        assert!(!dock_focus_allowed(false, false));
        assert!(!dock_focus_allowed(true, true));
        assert!(!dock_focus_allowed(false, true));
        let host = WindowId::from(1);
        let owner = MountOwner::default();
        let staged = owner.attach();
        let other = MountOwner::default().attach();
        assert!(dock_destination_matches(&staged, &staged, host, host, false));
        assert!(!dock_destination_matches(&other, &staged, host, host, false));
        assert!(!dock_destination_matches(&staged, &staged, host, WindowId::from(2), false));
        assert!(!dock_destination_matches(&staged, &staged, host, host, true));
        let replacement = owner.attach();
        assert!(!dock_destination_matches(&staged, &staged, host, host, false));
        assert!(!dock_destination_matches(&staged, &replacement, host, host, false));
    }

    #[::core::prelude::v1::test]
    fn table_search_reveal_requires_the_issued_publication_and_current_provider() {
        use super::{
            ActivationSource, CsvPlugin, HashMap, HashSet, LauncherResultActivationOrigin,
            LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults, Plugin, SearchOpen,
        };
        let row = LauncherSearchResult {
            action: CsvPlugin.search("csv").pop().unwrap(),
            origin: LauncherResultOrigin::Provider("csv".into()),
            display_label: None,
            hide_description: false,
        };
        let mut results = LauncherSearchResults::default();
        results.replace("csv".into(), vec![row.clone()], Default::default(), 10);
        let mut request = SearchOpen {
            generation: results.generation,
            index: 0,
            command_epoch: 9,
            query: "csv".into(),
            row: row.clone(),
            profile: TableUtilityProfile::Csv,
            origin: LauncherResultActivationOrigin::DashboardQuickTool,
            source: ActivationSource::Dashboard,
        };
        let current = |request: &SearchOpen, results: &LauncherSearchResults| {
            request.matches(results, "csv", 9, None, None, None)
        };
        assert!(current(&request, &results));
        assert!(!request.matches(&results, "table", 9, None, None, None));
        assert!(!request.matches(&results, "csv", 10, None, None, None));
        assert!(!request.matches(&results, "csv", 9, Some("csv"), None, None));
        assert!(!request.matches(&results, "csv", 9, None, Some(&HashSet::new()), None));
        let denied = HashMap::from([("csv".to_owned(), Vec::new())]);
        assert!(!request.matches(&results, "csv", 9, None, None, Some(&denied)));
        request.index = 1;
        assert!(!current(&request, &results));
        request.index = 0;
        request.profile = TableUtilityProfile::Table;
        assert!(!current(&request, &results));
        request.profile = TableUtilityProfile::Csv;
        results.actions[0].action.label.push('!');
        assert!(!current(&request, &results));
        results.replace("csv".into(), vec![row], Default::default(), 10);
        assert!(!current(&request, &results));
    }

    #[::core::prelude::v1::test]
    fn transfer_requires_a_current_unblocked_mount() {
        use super::TransferBlockers;
        let clear = TransferBlockers::default();
        assert!(clear.allows(true, false, false));
        assert!(!clear.allows(false, false, false));
        assert!(!clear.allows(true, true, false));
        assert!(!clear.allows(true, false, true));
        for blockers in [
            TransferBlockers { rehosting: true, ..clear },
            TransferBlockers { picking: true, ..clear },
            TransferBlockers { copying: true, ..clear },
            TransferBlockers { saving: true, ..clear },
            TransferBlockers { overwrite: true, ..clear },
        ] {
            assert!(!blockers.allows(true, false, false));
        }
    }

    #[::core::prelude::v1::test]
    fn profile_change_keeps_the_native_geometry_mount() {
        let source = include_str!("table_utility.rs");
        let change = source.split_once("    fn change_profile(").unwrap().1
            .split_once("    fn request_close(").unwrap().0;
        assert!(!change.contains("owner.attach("));
        assert!(change.contains("e.receipt.clone()"));
        assert!(change.contains("make_editors(receipt.clone()"));
        assert!(change.contains("observe_jump(receipt"));
    }

    struct ClipboardProbe {
        input: Result<String, ClipboardError>,
        writes: std::sync::Mutex<Vec<String>>,
        fail_write: bool,
    }

    impl ClipboardBackend for ClipboardProbe {
        fn read_text(&self) -> Result<String, ClipboardError> {
            self.input.clone()
        }

        fn write_text(&self, text: &str) -> Result<(), ClipboardError> {
            if self.fail_write {
                return Err(ClipboardError::Busy("busy".into()));
            }
            self.writes.lock().unwrap().push(text.to_owned());
            Ok(())
        }
    }

    #[test]
    fn table_file_navigation_handles_partial_pages_and_direct_jumps() {
        use super::{FilePageMove::*, file_page_target, record_file_page_navigation};
        let mut history = Vec::new();
        assert_eq!(file_page_target(First, 0, 9, 200, &history), None);
        assert_eq!(file_page_target(Previous, 0, 9, 200, &history), None);
        assert_eq!(file_page_target(Next, 0, 9, 200, &history), Some(9));
        record_file_page_navigation(&mut history, Next, 0, 9);
        record_file_page_navigation(&mut history, Next, 9, 15);
        assert_eq!(history.last(), Some(&9));
        assert_eq!(file_page_target(Previous, 15, 23, 200, &history), Some(9));
        record_file_page_navigation(&mut history, Previous, 15, 9);
        assert_eq!(history.last(), Some(&0));
        assert_eq!(file_page_target(Last, 9, 15, 200, &history), Some(192));
        record_file_page_navigation(&mut history, Last, 9, 192);
        assert!(history.is_empty());
        assert_eq!(file_page_target(Previous, 192, 200, 200, &history), Some(128));
        assert_eq!(file_page_target(Last, 192, 200, 200, &history), None);
        // Byte-limited pages can end before the aligned final page is complete.
        assert_eq!(file_page_target(Last, 192, 196, 200, &history), Some(199));
        assert_eq!(file_page_target(Last, 0, 5, 10, &history), Some(9));
        assert_eq!(file_page_target(Next, 0, 0, 10, &history), None);
        assert_eq!(file_page_target(First, 199, 200, 200, &history), Some(0));
        record_file_page_navigation(&mut history, First, 199, 0);
        assert!(history.is_empty());
    }

    #[test]
    fn table_large_source_preview_is_bounded_by_unicode_characters() {
        let source = "海".repeat(super::SOURCE_PREVIEW_CHARS + 1);
        let preview = super::bounded_cell_preview(&source, super::SOURCE_PREVIEW_CHARS);
        assert_eq!(preview.chars().count(), super::SOURCE_PREVIEW_CHARS + 1);
        assert!(preview.ends_with('…'));
    }

    #[::core::prelude::v1::test]
    fn table_hidden_source_hands_focus_to_frame_only_without_composition() {
        use super::{source_editor_visible, source_focus_handoff_required};
        let session = TableUtilitySession::new();
        let mut snapshot = session.snapshot();
        assert!(source_editor_visible(&snapshot));
        snapshot.source_is_inline_editable = false;
        assert!(!source_editor_visible(&snapshot));
        assert!(source_focus_handoff_required(false, true, false));
        assert!(!source_focus_handoff_required(true, true, false));
        assert!(!source_focus_handoff_required(false, false, false));
        assert!(!source_focus_handoff_required(false, true, true));
    }

    #[::core::prelude::v1::test]
    fn table_file_row_action_requires_the_exact_completed_page() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("pages.csv");
        let mut csv = String::from("name,value\n");
        for index in 0..130 {
            csv.push_str(&format!("row{index},{index}\n"));
        }
        std::fs::write(&path, csv).unwrap();
        let (sender, receiver) = mpsc::sync_channel(1);
        let mut session = TableUtilitySession::new();
        session.open_with_wake(Arc::new(move || { let _ = sender.try_send(()); })).unwrap();
        super::request_open_file(&mut session, TableUtilityProfile::Csv, path, true).unwrap();
        let initial = loop {
            let snapshot = session.snapshot();
            if !snapshot.file_page_pending && snapshot.file_page.is_some() { break snapshot; }
            receiver.recv_timeout(Duration::from_secs(5)).unwrap();
            session.poll();
        };
        let first = initial.file_page.as_ref().unwrap();
        assert!(super::file_backed(&initial));
        assert!(!super::source_editor_visible(&initial));
        assert_eq!(super::json_object_availability(&initial), None);
        let row = first.rows()[0].id();
        let identity = super::FilePageIdentity(first.clone());
        assert!(identity.current(&initial, row));
        session.request_file_page(first.next_row()).unwrap();
        let pending = session.snapshot();
        assert!(pending.file_page_pending);
        assert!(!identity.current(&pending, row));
        let completed = loop {
            let snapshot = session.snapshot();
            if !snapshot.file_page_pending
                && snapshot.file_page.as_ref().is_some_and(|page| page.start_row() == first.next_row())
            { break snapshot; }
            receiver.recv_timeout(Duration::from_secs(5)).unwrap();
            session.poll();
        };
        assert_eq!(pending.view_revision, completed.view_revision);
        assert!(!identity.current(&completed, row));
        let next = completed.file_page.as_ref().unwrap();
        let next_row = next.rows()[0].id();
        assert!(super::FilePageIdentity(next.clone()).current(&completed, next_row));
        assert!(!super::FilePageIdentity(next.clone()).current(&completed, row));
    }

    #[test]
    fn table_scan_preview_bounds_unicode_cells_and_preserves_source_ordinals() {
        let long = "海".repeat(160);
        let cells = ["first", "", long.as_str(), "fourth", "fifth", "hidden"];
        assert_eq!(
            super::scan_preview_row(42, cells.into_iter()),
            format!("Row 43    first        {}…    fourth    fifth", "海".repeat(128))
        );
    }

    #[test]
    fn table_file_open_and_json_publication() {
        use multi_launcher::table_utility::publication::{save_export_target, SaveOutcome};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("source.tsv");
        std::fs::write(&path, "name	value
Alpha	2
").unwrap();
        let target = dir.path().join("export.json");
        let (sender, receiver) = mpsc::sync_channel(1);
        let mut session = TableUtilitySession::new();
        session.open_with_wake(Arc::new(move || { let _ = sender.try_send(()); })).unwrap();
        super::request_open_file(&mut session, TableUtilityProfile::Csv, path.clone(), false).unwrap();
        for _ in 0..20 {
            if session.snapshot().can_export() { break; }
            receiver.recv_timeout(Duration::from_secs(5)).unwrap();
            session.poll();
        }
        assert!(session.snapshot().can_export());
        let operation = session.request_export(TableExportKind::Json(TableJsonShape::Arrays), false).unwrap();
        let receipt = loop {
            if let Some(receipt) = session.take_export_receipt(operation) { break receipt; }
            receiver.recv_timeout(Duration::from_secs(5)).unwrap();
            session.poll();
        };
        let multi_launcher::table_utility_session::TableExportPayload::Json(json) = receipt.payload.as_ref() else { panic!("expected JSON"); };
        let source = session.snapshot().source_path.unwrap();
        let owner = MountOwner::default();
        let mount = owner.attach();
        let captured_basis = Basis::capture(&session.snapshot(), &mount);
        assert!(copy_basis_current(captured_basis, &session.snapshot(), Some(&mount), false));
        assert!(!copy_basis_current(captured_basis, &session.snapshot(), Some(&mount), true));
        let replacement = owner.attach();
        assert!(!copy_basis_current(captured_basis, &session.snapshot(), Some(&replacement), false));
        assert!(save_export_target(Some(&source), &path, json.text.as_bytes(), true).is_err());
        std::fs::write(&target, "old").unwrap();
        assert_eq!(save_export_target(Some(&source), &target, json.text.as_bytes(), false).unwrap(), SaveOutcome::OverwriteRequired);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "old");
        assert_eq!(save_export_target(Some(&source), &target, json.text.as_bytes(), true).unwrap(), SaveOutcome::Saved);
        assert_eq!(std::fs::read_to_string(&target).unwrap(), json.text);
        assert_eq!(super::accepted_file_details(&session.snapshot()), None);
        let expected_rows = if session.parse_options().has_header { 1 } else { 2 };
        let bytes = std::fs::metadata(&path).unwrap().len();
        super::request_open_file(&mut session, TableUtilityProfile::Csv, path.clone(), true).unwrap();
        for _ in 0..20 {
            if session.snapshot().accepted_source.as_ref().and_then(|source| source.file_source()).is_some() { break; }
            receiver.recv_timeout(Duration::from_secs(5)).unwrap();
            session.poll();
        }
        assert!(session.snapshot().accepted_source.as_ref().and_then(|source| source.file_source()).is_some());
        assert_eq!(super::accepted_file_details(&session.snapshot()), Some((
            format!("{bytes} bytes · {expected_rows} validated rows · 2 columns"),
            Some(path.canonicalize().unwrap().display().to_string()),
        )));
        assert!(!session.export_receipt_is_current(&receipt));
        assert!(!copy_basis_current(captured_basis, &session.snapshot(), Some(&replacement), false));
    }
    #[test]
    fn table_clipboard_uses_explicit_current_selection_export() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let mut session = TableUtilitySession::new();
        session
            .open_with_wake(Arc::new(move || {
                let _ = sender.try_send(());
            }))
            .unwrap();
        let probe = ClipboardProbe {
            input: Ok("name,value\nAlpha,2\nBeta,5".into()),
            writes: Default::default(),
            fail_write: false,
        };
        assert!(session.source().is_empty());
        paste_source(&mut session, &probe).unwrap();
        assert_eq!(session.source(), "name,value\nAlpha,2\nBeta,5");
        session.set_filter("beta".into());
        for _ in 0..20 {
            if session.snapshot().can_export() {
                break;
            }
            receiver.recv_timeout(Duration::from_secs(5)).unwrap();
            session.poll();
        }
        assert!(session.snapshot().can_export());
        let owner = MountOwner::default();
        let mount = owner.attach();
        let snapshot = session.snapshot();
        let basis = Basis::capture(&snapshot, &mount);
        assert!(copy_basis_current(basis, &snapshot, Some(&mount), false));
        assert!(!copy_basis_current(basis, &snapshot, Some(&mount), true));
        let replacement = owner.attach();
        assert!(!copy_basis_current(basis, &snapshot, Some(&mount), false));
        assert!(!copy_basis_current(
            basis,
            &snapshot,
            Some(&replacement),
            false
        ));
        let operation = session.request_export(TableExportKind::Tsv, false).unwrap();
        let receipt = loop {
            if let Some(receipt) = session.take_export_receipt(operation) {
                break receipt;
            }
            receiver.recv_timeout(Duration::from_secs(5)).unwrap();
            session.poll();
        };
        assert!(session.export_receipt_is_current(&receipt));
        write_copy(&probe, &receipt).unwrap();
        assert_eq!(*probe.writes.lock().unwrap(), vec!["Beta\t5\n"]);
        let operation = session
            .request_export(TableExportKind::Json(TableJsonShape::Arrays), false)
            .unwrap();
        let json = loop {
            if let Some(receipt) = session.take_export_receipt(operation) {
                break receipt;
            }
            receiver.recv_timeout(Duration::from_secs(5)).unwrap();
            session.poll();
        };
        assert!(session.export_receipt_is_current(&json));
        write_copy(&probe, &json).unwrap();
        assert_eq!(
            probe.writes.lock().unwrap().last().unwrap(),
            "[[\"Beta\",\"5\"]]"
        );
        session.set_filter("alpha".into());
        assert!(!session.export_receipt_is_current(&receipt));
        let failed = ClipboardProbe {
            input: Err(ClipboardError::NonText),
            writes: Default::default(),
            fail_write: true,
        };
        assert!(paste_source(&mut session, &failed).is_err());
        assert_eq!(session.source(), "name,value\nAlpha,2\nBeta,5");
        assert!(write_copy(&failed, &receipt).is_err());
        session.shutdown();
    }

    #[test]
    fn table_view_profile_switch_retains_filtered_csv_until_explicit_parse() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let mut session = TableUtilitySession::new();
        switch_profile(&mut session, TableUtilityProfile::Csv);
        session
            .open_with_wake(Arc::new(move || {
                let _ = sender.try_send(());
            }))
            .unwrap();
        let text = "name,value\nAlpha,2\nBeta,5";
        session.inline_source_changed(text.into()).unwrap();
        assert!(session.snapshot().document.is_none());
        session.set_filter("beta".into());
        session.request_parse();
        let poll = |session: &mut TableUtilitySession| {
            receiver
                .recv_timeout(Duration::from_secs(5))
                .expect("table wake");
            session.poll();
        };
        poll(&mut session);
        poll(&mut session);
        let csv = session.snapshot();
        assert_eq!(csv.selected_visible_row_count, 1);
        let id = csv.projection.as_ref().unwrap().visible_rows()[0];
        assert_eq!(
            csv.document.as_ref().unwrap().row(id).unwrap().cells()[0],
            "Beta"
        );
        let owner = MountOwner::default();
        let first = owner.attach();
        let basis = Basis::capture(&csv, &first);
        let replaced = owner.attach();
        assert!(!basis.presentation.current(&first));
        assert!(!basis.presentation.current(&replaced));
        assert!(basis != Basis::capture(&csv, &replaced));
        session.close();
        switch_profile(&mut session, TableUtilityProfile::Table);
        session.open_with_wake(Arc::new(|| {})).unwrap();
        let retained = session.snapshot();
        assert!(Basis::capture(&csv, &replaced) != Basis::capture(&retained, &replaced));
        assert_eq!(
            retained.parse_options,
            TableUtilityProfile::Table.initial_parse_options()
        );
        assert!(!retained.accepted_options_are_current());
        assert_eq!(session.source(), text);
        assert_eq!(session.view_options().filter, "beta");
        assert_eq!(retained.projection.unwrap().visible_rows(), &[id]);
        assert_eq!(
            retained.document.unwrap().options(),
            TableUtilityProfile::Csv.initial_parse_options()
        );
        session.set_filter(String::new());
        poll(&mut session);
        session.request_parse();
        poll(&mut session);
        poll(&mut session);
        let table = session.snapshot();
        assert!(table.accepted_options_are_current());
        assert_eq!(table.selected_visible_row_count, 3);
        session.shutdown();
    }
}
