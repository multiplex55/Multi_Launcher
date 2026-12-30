//! GPUI presentation of the shared Markdown Studio document.
use super::note_editor::note_print::{
    PreviewHost, PreviewParent, PrintAssets, PrintDraft, PrintParent, PrintParentContext,
    PrintParentRead,
};
use super::*;
use gpui_kit::base::{
    Selectable, StyledExt as _,
    text::{MarkdownExtensions, TextView, TextViewState},
};
use multi_launcher::markdown_studio::{
    MarkdownDocument, MarkdownDocumentError, MarkdownSaveOutcome, MarkdownTransitionDecision,
    MarkdownTransitionOutcome,
};

const SOURCE_HINT: &str = "# Notes\n\nWrite Markdown here…";

fn studio_title(path: Option<&std::path::Path>) -> String {
    path.and_then(std::path::Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Untitled".into())
}

fn stack_studio_panes(host_width: f32, rem: f32) -> bool {
    // The host includes the editor's half-rem padding on both sides.
    host_width - rem < 880.
}

fn stacked_studio_split(mode: ViewMode, host_width: f32, rem: f32) -> bool {
    mode == ViewMode::Split && stack_studio_panes(host_width, rem)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StudioShortcut {
    New,
    Open,
    Save,
    SaveAs,
    Close,
    Undo,
    Redo,
}

fn studio_shortcut(key: &str, modifiers: Modifiers, source_focused: bool) -> Option<StudioShortcut> {
    let primary = if cfg!(target_os = "macos") {
        modifiers.platform && !modifiers.control
    } else {
        modifiers.control && !modifiers.platform
    };
    if !primary || modifiers.alt || modifiers.function {
        return None;
    }
    match (key, modifiers.shift, source_focused) {
        ("w", false, _) => Some(StudioShortcut::Close),
        ("n", false, true) => Some(StudioShortcut::New),
        ("o", false, true) => Some(StudioShortcut::Open),
        ("s", false, true) => Some(StudioShortcut::Save),
        ("s", true, true) => Some(StudioShortcut::SaveAs),
        ("z", false, true) => Some(StudioShortcut::Undo),
        ("z", true, true) | ("y", false, true) => Some(StudioShortcut::Redo),
        _ => None,
    }
}

fn studio_popup_owns_keyboard(window: &Window) -> bool {
    window.has_active_prompt()
        || context_stack_has_primary(&window.context_stack(), "PopupMenu")
}

mod authoring;
mod export;
pub(super) mod fence;
mod floating;
mod links;
mod outline;
mod jump;
mod preview_work;
pub(super) use floating::{
    DEFAULT_SIZE, KEY as FLOATING_KEY, MAX_SIZE, MIN_SIZE, render_current_frame,
};

const KEY: &str = "markdown-studio";
pub(super) const CLOSE_REQUIRED: &str =
    "Save or close Markdown Studio before quitting or restarting Multi Launcher.";

pub(super) fn provider_is_current(query: &str, action: &Action, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    let plugin = multi_launcher::plugins::markdown_studio::MarkdownStudioPlugin;
    search_providers::search_routed([&plugin as &dyn multi_launcher::plugin::Plugin], query, enabled, caps)
        .iter().any(|(name, row)| name == "markdown_studio" && row == action)
}

fn gesture_markdown_row_current(results: &LauncherSearchResults, query: &str, expected: &LauncherSearchResult,
    generation: u64, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    let (effective, filters) = multi_launcher::common::query::split_action_filters(query);
    results.resolve_result(generation, 0, query).is_some_and(|row| row == *expected
        && matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "markdown_studio")
        && row.action.action == "markdown:studio" && row.action.args.is_none()
        && provider_is_current(&effective, &row.action, enabled, caps)
        && multi_launcher::common::query::action_matches_filters(
            &multi_launcher::common::query::ActionFilterMetadata::from_action(&row.action), &filters))
}

struct GestureMarkdownOpen {
    receipt: gesture_query::GestureMarkdownOpenReceipt,
    source: utility_host::ColdUtilityOrigin,
    focus_lease: Arc<AtomicBool>,
    _focus_guard: Subscription,
}

struct ProvisionalMarkdownOpen {
    owner: EntityId,
    previous: Option<Entity<Studio>>,
    mount: utility_mount::MountReceipt,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct MarkdownSourceState {
    value: String,
    selection: std::ops::Range<usize>,
    reversed: bool,
}

impl MarkdownSourceState {
    fn capture(input: &TextareaState) -> Self {
        Self { value: input.value().to_string(), selection: input.selected_range(), reversed: input.is_selection_reversed() }
    }

    fn restore(self, input: &mut TextareaState, window: &mut Window, cx: &mut Context<TextareaState>) {
        input.set_value(self.value, window, cx);
        input.set_selected_range_with_direction(self.selection, self.reversed, cx);
    }
}

fn markdown_gesture_popup_allowed(mounted: bool, native: bool, idle: bool, modal: bool, prompt: bool, menu: bool) -> bool {
    mounted && native && idle && !modal && !prompt && !menu
}

fn markdown_gesture_restore_current<T: PartialEq>(owner: T, current: Option<T>, retired: bool) -> bool {
    current == Some(owner) && retired
}

fn markdown_gesture_popup_current(view: &Studio, mount: &utility_mount::MountReceipt, native: NativeWindow,
    window: &mut Window, cx: &mut Context<Studio>) -> bool {
    let contexts = window.context_stack();
    markdown_gesture_popup_allowed(mount.is_current() && mount.matches(&view.mount) && !view.rehosting && view.mounted(window.window_handle().window_id(), true),
        checked_native_window(window).ok().flatten() == Some(native) && checked_hash_popup_visible(native), view.gesture_idle(cx),
        window.has_active_dialog(cx) || context_stack_has_primary(&contexts, "Dialog") || context_stack_has_primary(&contexts, "AlertDialog"),
        window.has_active_prompt(), context_stack_has_primary(&contexts, "PopupMenu"))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ViewMode {
    Edit,
    Preview,
    Split,
}

#[derive(Clone, Copy)]
enum FileAction {
    Open,
    Save,
    SaveAs,
    Resolve(MarkdownTransitionDecision),
    ResolveSaveAs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FileOutcome {
    Cancelled,
    Changed,
    Saved,
    SaveAsRequired,
}

#[derive(Clone, Copy)]
enum AuthoringMenuKind {
    Format,
    Insert,
    Table,
}

#[derive(Clone)]
struct AuthoringSnapshot {
    host: WindowId,
    mount: utility_mount::MountReceipt,
    document_epoch: u64,
    revision: u64,
    path: Option<PathBuf>,
    source: String,
    selection: std::ops::Range<usize>,
    reversed: bool,
}

struct AuthoringMenu {
    position: Point<Pixels>,
    menu: Entity<PopupMenu>,
    mount: utility_mount::MountReceipt,
    _dismiss: Subscription,
}

pub(super) struct Studio {
    jump: jump::Paint,
    pub(super) root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    pub(super) native: Option<NativeWindow>,
    pub(super) admission: Arc<RestartAdmission>,
    mount_owner: utility_mount::MountOwner,
    pub(super) mount: utility_mount::MountReceipt,
    gesture_open: Option<GestureMarkdownOpen>,
    provisional_open: Option<ProvisionalMarkdownOpen>,
    document: Option<MarkdownDocument>,
    document_epoch: u64,
    source: Entity<TextareaState>,
    preview: Entity<TextViewState>,
    link_revision: Arc<AtomicU64>,
    preview_images: Arc<preview_work::Images>,
    preview_fences: Option<Arc<multi_launcher::notes_markdown::MarkdownPreview>>,
    preview_work: preview_work::Queue,
    print_preview: Option<PreviewHost>,
    print_revision: Arc<AtomicU64>,
    export: Option<Arc<std::sync::atomic::AtomicBool>>,
    source_subscription: Subscription,
    _source_observer: Subscription,
    authoring_menu: Option<AuthoringMenu>,
    table_context_cache: Option<(u64, u64, authoring::TableIndex)>,
    outline_index: outline::IndexCache,
    outline_moves: outline::Moves,
    outline_expanded: bool,
    outline_scroll: ScrollHandle,
    workspace_scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
    mode: ViewMode,
    pub(super) open: bool,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    preview_focus: FocusHandle,
    attached_width: f32,
    pub(super) message: Option<String>,
    pub(super) geometry_error: Option<String>,
}

impl Studio {
    fn new(
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mount_owner = utility_mount::MountOwner::default();
        let mount = mount_owner.attach();
        let source = cx.new(|cx| TextareaState::new(window, cx).placeholder(SOURCE_HINT));
        let source_subscription = Self::observe_source(&source, cx);
        let source_observer = Self::observe_source_state(&source, cx);
        Self {
            root,
            host: window.window_handle(),
            native,
            admission,
            mount_owner,
            mount,
            gesture_open: None,
            provisional_open: None,
            document: Some(MarkdownDocument::new()),
            jump: Default::default(),
            document_epoch: 1,
            source,
            source_subscription,
            _source_observer: source_observer,
            authoring_menu: None,
            table_context_cache: None,
            outline_index: outline::IndexCache::default(),
            outline_moves: outline::Moves::default(),
            outline_expanded: false,
            outline_scroll: ScrollHandle::new(),
            workspace_scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
            preview: cx.new(|cx| TextViewState::markdown("", cx)),
            link_revision: Arc::new(AtomicU64::new(0)),
            preview_images: Arc::default(),
            preview_fences: None,
            preview_work: preview_work::Queue::default(),
            print_preview: None,
            print_revision: Arc::new(AtomicU64::new(0)),
            export: None,
            mode: ViewMode::Split,
            open: true,
            popout: false,
            rehosting: false,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            preview_focus: cx.focus_handle(),
            attached_width: DEFAULT_SIZE.width,
            message: None,
            geometry_error: None,
        }
    }

    fn observe_source(source: &Entity<TextareaState>, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe(source, |studio, source, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && source.entity_id() == studio.source.entity_id()
            {
                studio.link_revision.fetch_add(1, Ordering::AcqRel);
                studio.sync_source(cx);
            }
        })
    }

    fn observe_source_state(
        source: &Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) -> Subscription {
        cx.observe(source, |_, _, cx| cx.notify())
    }

    fn sync_source(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(document) = &mut self.document else {
            return false;
        };
        if document.pending_transition().is_some() || !self.open {
            return self.open;
        }
        let source = self.source.read(cx).value();
        match document.replace_source(source.as_str()) {
            Ok(true) => {
                self.message = None;
                self.refresh_preview(cx);
                self.refresh_print_draft(cx);
                cx.notify();
                true
            }
            Ok(false) => true,
            Err(error) => {
                self.invalidate_print_parent(cx);
                self.message = Some(error.to_string());
                cx.notify();
                false
            }
        }
    }

    fn capture_authoring_snapshot(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AuthoringSnapshot> {
        if !self.open
            || self.mode == ViewMode::Preview
            || self.busy()
            || self.pending()
            || !self.input_owner_current(window, cx)
        {
            return None;
        }
        let document = self.document.as_ref()?;
        let input = self.source.read(cx);
        let source = input.value().to_string();
        let selection = input.selected_range();
        if document.source()? != source.as_str()
            || input.has_active_composition()
            || selection.start > selection.end
            || selection.end > source.len()
            || !source.is_char_boundary(selection.start)
            || !source.is_char_boundary(selection.end)
        {
            return None;
        }
        Some(AuthoringSnapshot {
            host: self.host.window_id(),
            mount: self.mount.clone(),
            document_epoch: self.document_epoch,
            revision: document.revision()?,
            path: document.path().map(std::path::Path::to_owned),
            source,
            selection,
            reversed: input.is_selection_reversed(),
        })
    }

    fn authoring_snapshot_current(
        &self,
        snapshot: &AuthoringSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.open
            || self.mode == ViewMode::Preview
            || self.busy()
            || self.pending()
            || self.rehosting
            || snapshot.host != self.host.window_id()
            || snapshot.host != window.window_handle().window_id()
            || snapshot.document_epoch != self.document_epoch
            || !snapshot.mount.matches(&self.mount)
            || !snapshot.mount.is_current()
            || !self.input_owner_current(window, cx)
        {
            return false;
        }
        let Some(document) = self.document.as_ref() else {
            return false;
        };
        if document.revision() != Some(snapshot.revision)
            || document.path() != snapshot.path.as_deref()
            || document.source() != Some(snapshot.source.as_str())
        {
            return false;
        }
        let input = self.source.read(cx);
        input.value().as_str() == snapshot.source.as_str()
            && input.selected_range() == snapshot.selection
            && input.is_selection_reversed() == snapshot.reversed
            && !input.has_active_composition()
    }

    fn current_authoring_selection(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(u64, std::ops::Range<usize>)> {
        if !self.open
            || self.mode == ViewMode::Preview
            || self.busy()
            || self.pending()
            || !self.input_owner_current(window, cx)
        {
            return None;
        }
        let document = self.document.as_ref()?;
        let source = document.source()?;
        let revision = document.revision()?;
        let input = self.source.read(cx);
        let value = input.value();
        let selection = input.selected_range();
        if value.as_str() != source
            || input.has_active_composition()
            || selection.start > selection.end
            || selection.end > source.len()
            || !source.is_char_boundary(selection.start)
            || !source.is_char_boundary(selection.end)
        {
            return None;
        }
        Some((revision, selection))
    }

    fn current_table_context(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<authoring::TableContext> {
        let (revision, selection) = self.current_authoring_selection(window, cx)?;
        let document = self.document.as_ref()?;
        let source = document.source()?;
        let epoch = self.document_epoch;
        if self
            .table_context_cache
            .as_ref()
            .is_none_or(|(cached_epoch, cached_revision, _)| {
                *cached_epoch != epoch || *cached_revision != revision
            })
        {
            let tables = authoring::table_index(source);
            self.table_context_cache = Some((epoch, revision, tables));
        }
        self.table_context_cache
            .as_ref()
            .filter(|(cached_epoch, cached_revision, _)| {
                *cached_epoch == epoch && *cached_revision == revision
            })
            .and_then(|(_, _, tables)| authoring::table_context_at(tables, selection.start))
    }

    fn outline_stamp(&self, window: &Window) -> Option<outline::Stamp> {
        let document = self.document.as_ref()?;
        Some(outline::Stamp {
            host: window.window_handle().window_id(),
            mount: self.mount.clone(),
            document_epoch: self.document_epoch,
            revision: document.revision()?,
            path: document.path().map(std::path::Path::to_owned),
        })
    }

    fn outline_owner_current(
        &self,
        stamp: &outline::Stamp,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.open
            || self.mode == ViewMode::Preview
            || self.busy()
            || self.pending()
            || self.rehosting
            || !stamp.mount.matches(&self.mount)
            || !stamp.mount.is_current()
            || stamp.host != self.host.window_id()
            || stamp.host != window.window_handle().window_id()
            || stamp.document_epoch != self.document_epoch
            || !self.input_owner_current(window, cx)
        {
            return false;
        }
        let Some(document) = self.document.as_ref() else {
            return false;
        };
        let input = self.source.read(cx);
        document.revision() == Some(stamp.revision)
            && document.path() == stamp.path.as_deref()
            && document
                .source()
                .is_some_and(|source| textarea_matches_source(input.text(), source))
            && !input.has_active_composition()
    }

    fn outline_drag_request_current(
        &mut self,
        drag: &outline::Drag,
        request: &outline::MoveRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(stamp) = self.outline_stamp(window) else {
            return false;
        };
        if !drag.stamp.matches(&stamp)
            || !request.stamp.matches(&stamp)
            || request.selected != drag.selected
            || self.outline_moves.has_review(&stamp)
            || !self.outline_owner_current(&stamp, window, cx)
        {
            return false;
        }
        self.document
            .as_ref()
            .and_then(MarkdownDocument::source)
            .is_some_and(|source| self.outline_moves.can_move(request, source))
    }

    fn outline_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.open || self.mode == ViewMode::Preview || self.busy() || self.pending() {
            return None;
        }
        let stamp = self.outline_stamp(window)?;
        let source = self.document.as_ref()?.source()?;
        let data = self
            .outline_index
            .get(stamp.document_epoch, stamp.revision, source);
        if data.headings.is_empty() {
            return None;
        }
        self.outline_moves.retire_stale(&stamp);
        let selection = self.source.read(cx).selected_range();
        let selected = data
            .headings
            .iter()
            .position(|heading| heading.byte_range.contains(&selection.start));
        let owns_input = self.outline_owner_current(&stamp, window, cx);
        let review = self
            .outline_moves
            .review(&stamp)
            .map(|(request, id, prepared)| outline::ReviewSummary {
                request: request.clone(),
                id,
                anchor_changes: prepared.anchor_changes.clone(),
            });
        let [up, down] = if owns_input && review.is_none() {
            data.sibling_requests(selected, &stamp).map(|request| {
                request.filter(|request| self.outline_moves.can_move(request, source))
            })
        } else {
            [None, None]
        };
        if let Some(heading_start) = self.outline_moves.take_reveal(&stamp) {
            if let Some(index) = data
                .headings
                .iter()
                .position(|heading| heading.byte_range.start == heading_start)
            {
                self.outline_scroll.scroll_to_item(index);
            }
        }
        let drag_hover = self.outline_moves.drag_hover(&stamp);
        Some(
            outline::View {
                jump: self.jump.clone(),
                studio: cx.entity().downgrade(),
                stamp,
                data,
                selected,
                up,
                down,
                review,
                message: self.outline_moves.message().map(str::to_owned),
                expanded: self.outline_expanded,
                owns_input,
                drag_hover,
                scroll: self.outline_scroll.clone(),
            }
            .into_any_element(),
        )
    }

    fn navigate_outline_heading(
        &mut self,
        stamp: &outline::Stamp,
        range: std::ops::Range<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.outline_owner_current(stamp, window, cx) {
            return;
        }
        let Some(source) = self.document.as_ref().and_then(MarkdownDocument::source) else {
            return;
        };
        if range.start >= range.end
            || range.end > source.len()
            || !source.is_char_boundary(range.start)
            || !source.is_char_boundary(range.end)
        {
            return;
        }
        self.source
            .update(cx, |input, cx| input.set_selected_range(range, cx));
        self.source.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn complete_outline_move(
        &mut self,
        window: &mut Window,
        action: outline::Action,
        cx: &mut Context<Self>,
    ) {
        if !self.open
            || self.busy()
            || self.pending()
            || !self.input_owner_current(window, cx)
            || !self.sync_source(cx)
        {
            return;
        }
        let Some(stamp) = self.outline_stamp(window) else {
            return;
        };
        if !self.outline_owner_current(&stamp, window, cx) {
            self.outline_moves.set_drag_hover(None);
            cx.notify();
            return;
        }
        let Some(source) = self.document.as_ref().and_then(MarkdownDocument::source) else {
            return;
        };
        let prepared = match self.outline_moves.apply_action(&stamp, source, action).map_err(MarkdownDocumentError::Edit) {
            Ok(Some(prepared)) => prepared,
            Ok(None) => {
                cx.notify();
                return;
            }
            Err(error) => {
                self.outline_moves.report_error(error);
                cx.notify();
                return;
            }
        };
        let applied = match self.document.as_mut() {
            Some(document) => document.apply_prepared_edit(&prepared.edit),
            None => return,
        };
        match applied {
            Ok(applied) => {
                let selection = prepared.moved_selection.start;
                self.source.update(cx, |input, cx| {
                    input.set_value(applied.source.clone(), window, cx);
                    input.set_selected_range(selection..selection, cx);
                });
                self.source.focus_handle(cx).focus(window, cx);
                self.message = None;
                self.refresh_preview(cx);
                self.refresh_print_draft(cx);
                if let Some(stamp) = self.outline_stamp(window) {
                    self.outline_moves.record_move(stamp, selection);
                }
                cx.notify();
            }
            Err(error) => {
                self.outline_moves.report_error(error);
                cx.notify();
            }
        }
    }

    fn complete_outline_drag(
        &mut self,
        drag: &outline::Drag,
        request: outline::MoveRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.outline_drag_request_current(drag, &request, window, cx) {
            self.outline_moves.set_drag_hover(None);
            cx.notify();
            return;
        }
        self.outline_moves.set_drag_hover(None);
        self.complete_outline_move(window, outline::Action::Prepare(request), cx);
    }

    fn open_authoring_menu(
        &mut self,
        kind: AuthoringMenuKind,
        position: Point<Pixels>,
        snapshot: AuthoringSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.authoring_menu.is_some() || !self.authoring_snapshot_current(&snapshot, window, cx)
        {
            return;
        }
        let table_context = match kind {
            AuthoringMenuKind::Table => {
                let Some(context) =
                    authoring::TableContext::at_selection(&snapshot.source, &snapshot.selection)
                else {
                    return;
                };
                Some(context)
            }
            _ => None,
        };
        let action = Rc::new(Cell::new(None));
        let picked = action.clone();
        let return_focus = self.source.focus_handle(cx);
        let action_context = return_focus.clone();
        let menu = PopupMenu::build(window, cx, move |menu, _, _| {
            let item = |label: &'static str, value: authoring::Action| {
                let picked = picked.clone();
                PopupMenuItem::new(label).on_click(move |_, _, _| picked.set(Some(value)))
            };
            let menu = menu.action_context(action_context);
            match kind {
                AuthoringMenuKind::Format => menu
                    .item(item("Bold", authoring::Action::Bold))
                    .item(item("Italic", authoring::Action::Italic))
                    .item(item("Strike", authoring::Action::Strike))
                    .item(item("Inline code", authoring::Action::InlineCode))
                    .item(item("Link…", authoring::Action::Link))
                    .item(item("Image…", authoring::Action::Image)),
                AuthoringMenuKind::Insert => menu
                    .item(item("Heading 1", authoring::Action::Heading(1)))
                    .item(item("Heading 2", authoring::Action::Heading(2)))
                    .item(item("Heading 3", authoring::Action::Heading(3)))
                    .item(item("Quote", authoring::Action::Quote))
                    .item(item("Bullet", authoring::Action::Bullet))
                    .item(item("Task", authoring::Action::Task))
                    .item(item("Code fence", authoring::Action::CodeFence))
                    .item(item("Wiki link", authoring::Action::WikiLink))
                    .item(item("2-column table", authoring::Action::TwoColumnTable)),
                AuthoringMenuKind::Table => {
                    let Some(context) = table_context else {
                        return menu;
                    };
                    let mut menu = menu;
                    if context.has_insert_row() {
                        menu = menu.item(item(
                            "Insert row below",
                            authoring::Action::Table(authoring::TableAction::InsertRowBelow),
                        ));
                    }
                    if context.has_insert_column() {
                        menu = menu.item(item(
                            "Insert column",
                            authoring::Action::Table(authoring::TableAction::InsertColumn),
                        ));
                    }
                    if context.has_remove_row() {
                        menu = menu.item(item(
                            "Remove last row",
                            authoring::Action::Table(authoring::TableAction::RemoveLastRow),
                        ));
                    }
                    if context.has_remove_column() {
                        menu = menu.item(item(
                            "Remove last column",
                            authoring::Action::Table(authoring::TableAction::RemoveLastColumn),
                        ));
                    }
                    if context.has_first_cell() {
                        menu = menu.item(item(
                            "Set first cell",
                            authoring::Action::Table(authoring::TableAction::SetFirstCell),
                        ));
                    }
                    menu
                }
            }
        });
        let popup_focus = menu.focus_handle(cx);
        let owner = cx.weak_entity();
        let menu_mount = snapshot.mount.clone();
        let dismissed_action = action.clone();
        let dismissed_snapshot = snapshot.clone();
        let dismissed_focus = return_focus.clone();
        let dismiss = window.subscribe(
            &menu,
            cx,
            move |dismissed, _: &DismissEvent, window, app| {
                let _ = owner.update(app, |studio, cx| {
                    if !studio.authoring_menu.as_ref().is_some_and(|open| {
                        open.menu == dismissed && open.mount.matches(&menu_mount)
                    }) {
                        return;
                    }
                    studio.authoring_menu = None;
                    cx.notify();
                    let owner = cx.weak_entity();
                    let action = dismissed_action.clone();
                    let snapshot = dismissed_snapshot.clone();
                    let return_focus = dismissed_focus.clone();
                    let popup_focus = popup_focus.clone();
                    let mount = menu_mount.clone();
                    window.defer(cx, move |window, app| {
                        let _ = owner.update(app, |studio, cx| {
                            if !mount.matches(&studio.mount)
                                || !mount.is_current()
                                || !window.is_window_active()
                                || window.focused(cx).is_some_and(|focus| {
                                    focus != return_focus && !popup_focus.contains(&focus, window)
                                })
                                || !studio.authoring_snapshot_current(&snapshot, window, cx)
                            {
                                return;
                            }
                            return_focus.focus(window, cx);
                            let Some(action) = action.take() else {
                                return;
                            };
                            studio.apply_authoring_action(&snapshot, action, window, cx);
                        });
                    });
                });
            },
        );
        self.authoring_menu = Some(AuthoringMenu {
            position,
            menu,
            mount: snapshot.mount,
            _dismiss: dismiss,
        });
        if let Some(open) = self.authoring_menu.as_ref() {
            open.menu.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
    }

    fn render_authoring_menu(&mut self) -> Option<AnyElement> {
        let open = self.authoring_menu.as_ref()?;
        if !self.open
            || self.busy()
            || self.pending()
            || !open.mount.matches(&self.mount)
            || !open.mount.is_current()
        {
            self.authoring_menu = None;
            return None;
        }
        Some(
            deferred(
                anchored()
                    .position(open.position)
                    .snap_to_window_with_margin(px(8.0))
                    .anchor(Anchor::TopLeft)
                    .child(open.menu.clone()),
            )
            .with_priority(gpui_kit::base::POPUP_PRIORITY)
            .into_any_element(),
        )
    }

    fn apply_authoring_action(
        &mut self,
        snapshot: &AuthoringSnapshot,
        action: authoring::Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.authoring_snapshot_current(snapshot, window, cx) {
            return;
        }
        let edit = match authoring::prepare(&snapshot.source, snapshot.selection.clone(), action) {
            Ok(edit) => edit,
            Err(error) => {
                self.message = Some(error);
                cx.notify();
                return;
            }
        };
        let applied = match self.document.as_mut() {
            Some(document) => document.apply_prepared_edit(&edit),
            None => return,
        };
        match applied {
            Ok(applied) => {
                self.source.update(cx, |input, cx| {
                    input.set_value(applied.source.clone(), window, cx);
                    input.set_selected_range_with_direction(
                        applied.selection,
                        snapshot.reversed,
                        cx,
                    );
                });
                self.message = None;
                self.refresh_preview(cx);
                self.refresh_print_draft(cx);
                self.source.focus_handle(cx).focus(window, cx);
                cx.notify();
            }
            Err(error) => {
                self.message = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn install_source(
        &mut self,
        keep_selection: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(source) = self.document.as_ref().and_then(MarkdownDocument::source) else {
            return;
        };
        if self.source.read(cx).value().as_str() != source {
            self.source.update(cx, |input, cx| {
                let selection = input.selected_range();
                input.set_value(source.to_owned(), window, cx);
                if keep_selection {
                    input.set_selected_range(selection, cx);
                }
            });
        }
        self.refresh_preview(cx);
        self.refresh_print_draft(cx);
        cx.notify();
    }

    fn refresh_preview(&mut self, cx: &mut Context<Self>) {
        self.link_revision.fetch_add(1, Ordering::AcqRel);
        let Some(document) = &self.document else {
            return;
        };
        let Some(source) = document.source() else {
            return;
        };
        self.preview
            .update(cx, |preview, cx| preview.set_text(source, cx));

        self.preview_images = Arc::default();
        self.preview_fences = None;
        let base = document
            .path()
            .and_then(std::path::Path::parent)
            .map(std::path::Path::to_owned);
        self.preview_work.request(source.to_owned(), base);
        self.start_preview_work(cx);
    }

    fn start_preview_work(&mut self, cx: &mut Context<Self>) {
        let Some(request) = self.preview_work.start() else {
            return;
        };
        let revision = request.revision;
        let background = cx.background_executor().clone();
        cx.spawn(async move |studio, cx| {
            let delay = request.delay();
            if !delay.is_zero() {
                background.timer(delay).await;
            }
            let result = if request.cancelled() {
                None
            } else {
                Some(background.spawn(async move { request.analyze() }).await)
            };
            let _ = studio.update(cx, |studio, cx| {
                if studio.preview_work.finish(revision)
                    && studio.open
                    && let Some((images, fences)) = result
                {
                    studio.preview_images = Arc::new(images);
                    studio.preview_fences = fences;
                    cx.notify();
                }
                studio.start_preview_work(cx);
            });
        })
        .detach();
    }

    fn refresh_print_draft(&mut self, cx: &mut Context<Self>) {
        self.print_revision.fetch_add(1, Ordering::AcqRel);
        if let Some(host) = self.print_host()
            && let Some(draft) = self.print_draft(cx)
        {
            host.view
                .update(cx, |preview, cx| preview.replace_draft(draft, cx));
        }
    }

    fn invalidate_print_parent(&self, cx: &mut Context<Self>) {
        self.print_revision.fetch_add(1, Ordering::AcqRel);
        if let Some(host) = self.print_host() {
            host.view.update(cx, |preview, cx| {
                preview.invalidate_output();
                cx.notify();
            });
        }
    }

    fn open_print(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.input_owner_current(window, cx)
            && !self.busy()
            && !self.pending()
            && self.sync_source(cx)
        {
            self.open_shared_print_preview(window, cx);
        }
    }
    pub(super) fn replace_mount(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owns_provisional = self.rehosting && self.provisional_open.as_ref()
            .is_some_and(|open| open.mount.is_current() && open.mount.matches(&self.mount));
        self.sync_source(cx);
        let source = MarkdownSourceState::capture(self.source.read(cx));
        self.source = cx.new(|cx| TextareaState::new(window, cx).placeholder(SOURCE_HINT));
        self.source.update(cx, |input, cx| {
            source.restore(input, window, cx);
        });
        self.source_subscription = Self::observe_source(&self.source, cx);
        self._source_observer = Self::observe_source_state(&self.source, cx);
        self.host = host;
        self.native = native;
        self.mount = self.mount_owner.attach();
        if owns_provisional && let Some(open) = self.provisional_open.as_mut() { open.mount = self.mount.clone(); }
        self.authoring_menu = None;
        self.table_context_cache = None;
        self.invalidate_print_parent(cx);
    }

    pub(super) fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.popout == popout && self.host.window_id() == id && self.mount.is_current()
    }

    fn gesture_idle(&self, cx: &App) -> bool {
        self.document.as_ref().is_some_and(|document| document.pending_transition().is_none()
            && ((!self.open && document.source().is_none()) || document.source() == Some(self.source.read(cx).value().as_str())))
            && !self.admission.is_fenced() && self.export.is_none() && self.print_preview.is_none()
            && self.authoring_menu.is_none() && {
                let source = self.source.read(cx);
                source.preflight_transfer_to(source).is_ok()
            }
    }

    pub(super) fn gesture_open_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open.as_ref().is_none_or(|open| open.receipt.current(root, cx))
            && self.provisional_open.as_ref().is_none_or(|open| open.mount.is_current() && open.mount.matches(&self.mount)
                && root.markdown_studio.as_ref().is_some_and(|view| view.entity_id() == open.owner))
    }

    pub(super) fn gesture_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_open_current(root, cx) && self.gesture_open.as_ref().is_none_or(|open| {
            !modal && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack())
                && self.rehosting && self.gesture_idle(cx) && open.focus_lease.load(Ordering::Acquire)
                && root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                && open.source.host.window_id() == window.window_handle().window_id()
                && checked_native_window(window).ok().flatten() == Some(open.source.native)
                && current_foreground_identity() == Some(open.source.native.identity)
                && window.is_window_active() && open.source.focus.is_focused(window)
                && root.external_owner_is_current(Some(&open.source.focus), window, cx)
        })
    }

    pub(super) fn set_hosted_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if value || self.provisional_open.is_none() { return; }
        if self.popout {
            self.gesture_open = None;
            self.provisional_open = None;
        } else {
            self.rollback_gesture_open(cx);
        }
    }

    fn rollback_gesture_open(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.provisional_open.take() else { return; };
        if !open.mount.is_current() || !open.mount.matches(&self.mount) { return; }
        let host = self.host.window_id();
        let native = self.native;
        self.shutdown(cx);
        let retired = self.mount.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                let owns = root.markdown_studio.as_ref().is_some_and(|view| {
                    let view = view.read(cx);
                    !view.open && !retired.is_current() && retired.matches(&view.mount)
                });
                if !markdown_gesture_restore_current(open.owner, root.markdown_studio.as_ref().map(|view| view.entity_id()), owns) { return; }
                root.markdown_studio = open.previous;
                root.floating_workspace.unmount(FLOATING_KEY);
                if root.markdown_studio_popup.as_ref().is_some_and(|popup| popup.window.window_id() == host && popup.native == native)
                    && let Some(popup) = root.markdown_studio_popup.take() {
                    let retiring = RetiringHashWindow { window: popup.window, native_window: popup.native };
                    root.markdown_studio_retiring.push(retiring);
                    let weak = cx.entity().downgrade();
                    cx.spawn(async move |_, cx| {
                        if remove_and_wait_for_hash_window(cx, retiring).await {
                            let _ = weak.update(cx, |root, _| root.markdown_studio_retiring.retain(|item| item.window.window_id() != host));
                        }
                    }).detach();
                }
                cx.notify();
            });
        }).detach();
    }

    fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open
            && (self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window))
    }

    pub(super) fn focus_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.mounted(window.window_handle().window_id(), self.popout) {
            if self.mode == ViewMode::Preview {
                self.preview_focus.focus(window, cx);
            } else {
                self.source.focus_handle(cx).focus(window, cx);
            }
        }
    }

    fn input_owner_current(&self, window: &mut Window, cx: &mut App) -> bool {
        self.mounted(window.window_handle().window_id(), self.popout)
            && !self.rehosting
            && !self.admission.is_fenced()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && checked_native_window(window).ok().flatten() == self.native
            && self
                .native
                .is_some_and(|native| current_foreground_identity() == Some(native.identity))
            && (self.popout
                || self.root.upgrade().is_some_and(|root| {
                    root.read(cx).floating_workspace.focused_window() == Some(FLOATING_KEY)
                }))
    }

    pub(super) fn accepts_dock(
        &self,
        receipt: &utility_mount::MountReceipt,
        window: WindowId,
    ) -> bool {
        self.rehosting && self.mount.matches(receipt) && self.mounted(window, false)
    }

    pub(super) fn busy(&self) -> bool {
        self.document.is_none() || self.rehosting
    }

    fn request_rehost(&mut self, target: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.rehost(target, self.input_owner_current(window, cx), cx);
    }

    fn rehost(&mut self, target: bool, authorized: bool, cx: &mut Context<Self>) {
        if !authorized || self.busy() || self.popout == target || self.pending() {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let source = self.source.read(cx);
        if source.preflight_transfer_to(source).is_err() {
            self.message = Some("Finish editing the source before moving Markdown Studio.".into());
            cx.notify();
            return;
        }
        let visibility_revision = root
            .read(cx)
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let gesture = self.native.map(|source| hash_dock::Gesture {
            source,
            foreground_authorized: true,
            visibility_revision,
        });
        if !self.sync_source(cx) {
            return;
        }
        self.rehosting = true;
        self.invalidate_print_parent(cx);
        let mount = self.mount.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_markdown_studio_rehost(target, gesture, mount, cx)
            });
        })
        .detach();
        cx.notify();
    }

    pub(super) fn pending(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|document| document.pending_transition().is_some())
    }

    fn blocks_root_close(&self, cx: &App) -> bool {
        self.open
            && (self.busy()
                || self.document.as_ref().is_some_and(|document| {
                    document.is_dirty()
                        || document
                            .source()
                            .is_some_and(|source| source != self.source.read(cx).value().as_str())
                }))
    }

    pub(super) fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.gesture_open = None;
        self.provisional_open = None;
        self.cancel_export();
        self.close_print_preview(cx);
        self.mount_owner.retire();
        self.preview_work.close();
        self.preview_images = Arc::default();
        self.preview_fences = None;
        self.open = false;
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.input_owner_current(window, cx) && self.request_close(cx) {
            self.finish_close(window, cx);
        }
    }

    pub(super) fn request_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.busy() || self.pending() {
            return false;
        }
        if !self.sync_source(cx) {
            return false;
        }
        let Some(document) = &mut self.document else {
            return false;
        };
        match document.request_close() {
            Ok(MarkdownTransitionOutcome::Applied) => {
                self.cancel_export();
                self.close_print_preview(cx);
                true
            }
            Ok(_) => {
                self.cancel_export();
                cx.notify();
                false
            }
            Err(error) => {
                self.message = Some(error.to_string());
                cx.notify();
                false
            }
        }
    }

    fn finish_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let restore_focus = self.owns_focus(window, cx);
        self.shutdown(cx);
        let root = self.root.clone();
        if self.popout {
            window.defer(cx, move |window, app| {
                let _ = root.update(app, |root, cx| {
                    if root.markdown_studio_popup.as_ref().is_some_and(|popup| {
                        popup.window.window_id() == window.window_handle().window_id()
                    }) {
                        root.drain_markdown_studio_geometry(cx, true);
                    }
                });
                window.remove_window();
            });
            return;
        }
        let owner = cx.entity_id();
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| {
                if root
                    .markdown_studio
                    .as_ref()
                    .is_some_and(|view| view.entity_id() == owner && !view.read(cx).open)
                {
                    root.floating_workspace.unmount(FLOATING_KEY);
                    if restore_focus && window.is_window_active() && !window.has_active_dialog(cx) {
                        root.query.focus_handle(cx).focus(window, cx);
                    }
                    cx.notify();
                }
            });
        });
    }

    fn edit_history(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_owner_current(window, cx) || self.busy() || self.pending() {
            return;
        }
        if !self.sync_source(cx) {
            return;
        }
        let Some(document) = &mut self.document else {
            return;
        };
        let result = if redo {
            document.redo()
        } else {
            document.undo()
        };
        match result {
            Ok(true) => self.install_source(true, window, cx),
            Ok(false) => {}
            Err(error) => {
                self.message = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn new_document(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.input_owner_current(window, cx) || self.busy() || self.pending() {
            return;
        }
        if !self.sync_source(cx) {
            return;
        }
        self.link_revision.fetch_add(1, Ordering::AcqRel);
        let Some(document) = &mut self.document else {
            return;
        };
        match document.request_new() {
            Ok(MarkdownTransitionOutcome::Applied) => {
                self.cancel_export();
                self.document_epoch = self.document_epoch.wrapping_add(1).max(1);
                self.close_print_preview(cx);
                self.install_source(false, window, cx);
            }
            Ok(_) => {
                self.cancel_export();
                cx.notify();
            }
            Err(error) => {
                self.message = Some(error.to_string());
                cx.notify();
            }
        }
    }

    fn document_shortcut(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let source = self.source.read(cx);
        let source_focused = source.focus_handle(cx).is_focused(window);
        if studio_popup_owns_keyboard(window)
            || (source_focused && source.has_active_composition())
        {
            return;
        }
        let Some(shortcut) = studio_shortcut(
            event.keystroke.key.as_str(),
            event.keystroke.modifiers,
            source_focused,
        ) else {
            return;
        };
        match shortcut {
            StudioShortcut::New => self.new_document(window, cx),
            StudioShortcut::Open if !self.pending() => self.file_action(FileAction::Open, window, cx),
            StudioShortcut::Save if !self.pending() => self.file_action(FileAction::Save, window, cx),
            StudioShortcut::SaveAs if !self.pending() => self.file_action(FileAction::SaveAs, window, cx),
            StudioShortcut::Close => self.close(window, cx),
            StudioShortcut::Undo => self.edit_history(false, window, cx),
            StudioShortcut::Redo => self.edit_history(true, window, cx),
            _ => return,
        }
        window.prevent_default();
        cx.stop_propagation();
    }

    fn picker_default_directory(&self, cx: &App) -> Option<PathBuf> {
        self.root.upgrade().map(|root| root.read(cx).app_data_root.path().to_path_buf())
    }

    fn file_action(&mut self, action: FileAction, window: &mut Window, cx: &mut Context<Self>) {
        if self.export.is_some() {
            return;
        }
        if !self.input_owner_current(window, cx) || self.busy() {
            return;
        }
        if !self.sync_source(cx) {
            return;
        }
        let Some(native) = self.native else { return };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.link_revision.fetch_add(1, Ordering::AcqRel);
        self.invalidate_print_parent(cx);
        let Some(mut document) = self.document.take() else {
            return;
        };
        let host = self.host;
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let choose = matches!(
            action,
            FileAction::Open | FileAction::SaveAs | FileAction::ResolveSaveAs
        ) || matches!(action, FileAction::Save) && document.path().is_none();
        let picker = choose.then(|| {
            let dialog = rfd::FileDialog::new()
                .set_parent(&*window)
                .add_filter("Markdown (*.md)", &["md"]);
            (dialog, self.picker_default_directory(cx))
        });
        if !choose {
            self.message = None;
        }
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let result = if !worker_mount.is_current() || !native_window_is_valid(native) {
                Ok(FileOutcome::Cancelled)
            } else {
                run_file_action(
                    &mut document,
                    action,
                    picker,
                    || worker_mount.is_current() && native_window_is_valid(native),
                    native,
                )
            };
            (document, result)
        });
        cx.spawn(async move |view, cx| {
            let (document, result) = task.await;
            let _ = host.update(cx, |_, window, app| {
                let _ = view.update(app, |studio, cx| {
                    if !studio.mount.matches(&mount) || !studio.open {
                        return;
                    }
                    studio.document = Some(document);
                    match result {
                        Ok(FileOutcome::Changed) => {
                            studio.message = None;
                            studio.document_epoch = studio.document_epoch.wrapping_add(1).max(1);
                            studio.close_print_preview(cx);
                            if studio
                                .document
                                .as_ref()
                                .is_some_and(|doc| doc.source().is_none())
                            {
                                studio.finish_close(window, cx);
                            } else {
                                studio.install_source(false, window, cx);
                            }
                        }
                        Ok(FileOutcome::SaveAsRequired) => {
                            studio.file_action(FileAction::ResolveSaveAs, window, cx)
                        }
                        Ok(FileOutcome::Saved) => {
                            studio.refresh_preview(cx);
                            studio.refresh_print_draft(cx);
                            studio.message = Some("Saved.".into());
                        }
                        Ok(FileOutcome::Cancelled) if matches!(action, FileAction::Open) && studio.pending() => {
                            // A chosen Open path started a dirty-document review.
                            studio.message = None;
                        }
                        Ok(FileOutcome::Cancelled) => {}
                        Err(error) => studio.message = Some(error.to_string()),
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }
}

impl PrintParentRead for Studio {
    fn print_host(&self) -> Option<&PreviewHost> {
        self.print_preview.as_ref()
    }

    fn print_context(&self) -> PrintParentContext<'_> {
        PrintParentContext {
            root: &self.root,
            mount: &self.mount,
            revision: &self.print_revision,
            admission: &self.admission,
            popout: self.popout,
            ready: self.open && !self.busy() && !self.pending(),
        }
    }

    fn print_draft(&self, app: &App) -> Option<PrintDraft> {
        let document = self.document.as_ref()?;
        let source = self.source.read(app).value();
        if document.source()? != source.as_str() {
            return None;
        }
        let path = document.path().map(std::path::Path::to_owned);
        let base = path
            .as_deref()
            .and_then(std::path::Path::parent)
            .map(std::path::Path::to_owned);
        Some(PrintDraft {
            source,
            path,
            assets: PrintAssets::Studio(base),
        })
    }
}

impl PreviewParent for Studio {
    fn weak_print_parent(view: WeakEntity<Self>) -> PrintParent {
        PrintParent::Studio(view)
    }

    fn print_slot(&mut self) -> &mut Option<PreviewHost> {
        &mut self.print_preview
    }

    fn set_print_error(&mut self, message: String) {
        self.message = Some(message);
    }
}
fn textarea_matches_source(text: &gpui_kit::base::input::Rope, source: &str) -> bool {
    let mut remaining = source;
    for chunk in text.chunks() {
        let Some(rest) = remaining.strip_prefix(chunk) else {
            return false;
        };
        remaining = rest;
    }
    remaining.is_empty()
}

// Directory probes can touch remote paths. Only call on the picker worker.
fn picker_directory(path: Option<&std::path::Path>, fallback: Option<PathBuf>) -> Option<PathBuf> {
    path.and_then(|path| path.parent())
        .filter(|parent| parent.is_dir()).map(|parent| parent.to_path_buf())
        .or_else(|| fallback.filter(|path| path.is_dir()))
}

fn picker_defaults(
    document: &MarkdownDocument,
    action: FileAction,
    default_directory: Option<PathBuf>,
) -> (Option<PathBuf>, Option<String>) {
    let directory = picker_directory(document.path(), default_directory);
    let name = matches!(action, FileAction::Save | FileAction::SaveAs | FileAction::ResolveSaveAs)
        .then(|| document.save_picker_name());
    (directory, name)
}

fn run_file_action(
    document: &mut MarkdownDocument,
    action: FileAction,
    picker: Option<(rfd::FileDialog, Option<PathBuf>)>,
    current: impl Fn() -> bool,
    native: NativeWindow,
) -> Result<FileOutcome, MarkdownDocumentError> {
    if let Some((mut picker, default_directory)) = picker {
        let (directory, name) = picker_defaults(document, action, default_directory);
        if let Some(directory) = directory {
            picker = picker.set_directory(directory);
        }
        if let Some(name) = name {
            picker = picker.set_file_name(name);
        }
        if !current() || current_foreground_identity() != Some(native.identity) {
            return Ok(FileOutcome::Cancelled);
        }
        let path = if matches!(action, FileAction::Open) {
            picker.pick_file()
        } else {
            picker.save_file()
        };
        let Some(path) = path.filter(|_| current()) else {
            return Ok(FileOutcome::Cancelled);
        };
        return apply_chosen_path(document, action, path);
    }
    match action {
        FileAction::Save => document.save().map(|outcome| match outcome {
            MarkdownSaveOutcome::Saved => FileOutcome::Saved,
            MarkdownSaveOutcome::SaveAsRequired => FileOutcome::Cancelled,
        }),
        FileAction::Resolve(decision) => document.resolve_pending(decision).map(transition_outcome),
        _ => Ok(FileOutcome::Cancelled),
    }
}

fn apply_chosen_path(
    document: &mut MarkdownDocument,
    action: FileAction,
    path: PathBuf,
) -> Result<FileOutcome, MarkdownDocumentError> {
    if matches!(action, FileAction::Open) {
        return document.request_open(path).map(transition_outcome);
    }
    let path = multi_launcher::notes_markdown::publication::ensure_extension(path, "md");
    if matches!(action, FileAction::ResolveSaveAs) {
        document
            .resolve_pending_save_as(path)
            .map(transition_outcome)
    } else {
        document.save_as(path).map(|_| FileOutcome::Saved)
    }
}

fn transition_outcome(outcome: MarkdownTransitionOutcome) -> FileOutcome {
    match outcome {
        MarkdownTransitionOutcome::Applied => FileOutcome::Changed,
        MarkdownTransitionOutcome::SaveAsRequired => FileOutcome::SaveAsRequired,
        MarkdownTransitionOutcome::Cancelled | MarkdownTransitionOutcome::DecisionRequired => {
            FileOutcome::Cancelled
        }
    }
}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let publisher = self.prepare_jump(window, cx);
        let prompt = self.document.as_ref().and_then(MarkdownDocument::pending_transition)
            .map(|transition| transition.review_prompt());
        let busy = self.busy();
        let locked = prompt.is_some() || busy;
        let file_locked = locked || self.export.is_some();
        let path = self.document.as_ref().and_then(MarkdownDocument::path);
        let title = studio_title(path);
        let full_path = path.map(|path| path.display().to_string());
        let dirty = self
            .document
            .as_ref()
            .is_some_and(MarkdownDocument::is_dirty);
        let can_undo = self
            .document
            .as_ref()
            .is_some_and(MarkdownDocument::can_undo);
        let can_redo = self
            .document
            .as_ref()
            .is_some_and(MarkdownDocument::can_redo);
        let authoring_available = self.current_authoring_selection(window, cx).is_some();
        let table_context = if self.mode == ViewMode::Preview {
            None
        } else {
            self.current_table_context(window, cx)
        };
        let toolbar = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                self.jump.button(Button::new("studio-new")
                    .label("New")
                    .disabled(locked)
                    .on_click(cx.listener(|studio, _, window, cx| studio.new_document(window, cx))), "studio-new", "New", !locked, cx),
            )
            .children(
                [
                    ("studio-open", "Open…", FileAction::Open),
                    ("studio-save", "Save", FileAction::Save),
                    ("studio-save-as", "Save As…", FileAction::SaveAs),
                ]
                .into_iter()
                .map(|(id, label, action)| {
                    self.jump.button(Button::new(id)
                        .label(label)
                        .disabled(file_locked)
                        .on_click(cx.listener(move |studio, _, window, cx| {
                            studio.file_action(action, window, cx)
                        })), id, label, !file_locked, cx)
                }),
            )
            .child(self.render_export_menu(locked, cx))
            .child(
                div()
                    .id("studio-document-title")
                    .max_w(px(260.))
                    .overflow_hidden()
                    .when_some(full_path, |title, path| {
                        title.tooltip(move |_, cx| {
                            cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(path.clone()))
                                .into()
                        })
                    })
                    .child(Label::new(title).font_semibold().truncate()),
            )
            .when(dirty, |bar| bar.child(Label::new("Unsaved changes").font_semibold()))
            .child(
                self.jump.button(Button::new("studio-close")
                    .label("Close")
                    .disabled(locked)
                    .on_click(cx.listener(|studio, _, window, cx| studio.close(window, cx))), "studio-close", "Close", !locked, cx),
            )
            .child(
                self.jump.button(Button::new("studio-presentation")
                    .label(if self.popout { "Dock" } else { "Pop Out" })
                    .disabled(locked)
                    .on_click(cx.listener(|studio, _, window, cx| {
                        studio.request_rehost(!studio.popout, window, cx)
                    })), "studio-presentation", "Dock or Pop Out", !locked, cx),
            );
        let mut modes = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .children(
                [
                    ("studio-edit", "Edit", ViewMode::Edit),
                    ("studio-preview", "Preview", ViewMode::Preview),
                    ("studio-split", "Split", ViewMode::Split),
                ]
                .into_iter()
                .map(|(id, label, mode)| {
                    self.jump.button(Button::new(id)
                        .label(label)
                        .selected(self.mode == mode)
                        .disabled(locked)
                        .on_click(cx.listener(move |studio, _, window, cx| {
                            if studio.input_owner_current(window, cx) {
                                studio.sync_source(cx);
                                studio.link_revision.fetch_add(1, Ordering::AcqRel);
                                studio.mode = mode;
                                studio.focus_host(window, cx);
                                cx.notify();
                            }
                        })), id, label, !locked, cx)
                }),
            )
            .child(
                self.jump.button(Button::new("studio-undo")
                    .label("Undo")
                    .disabled(locked || !can_undo)
                    .on_click(
                        cx.listener(|studio, _, window, cx| studio.edit_history(false, window, cx)),
                    ), "studio-undo", "Undo", !locked && can_undo, cx),
            )
            .child(
                self.jump.button(Button::new("studio-redo")
                    .label("Redo")
                    .disabled(locked || !can_redo)
                    .on_click(
                        cx.listener(|studio, _, window, cx| studio.edit_history(true, window, cx)),
                    ), "studio-redo", "Redo", !locked && can_redo, cx),
            );
        let mut authoring_controls = Vec::new();
        if self.mode != ViewMode::Preview {
            let format_position = Rc::new(Cell::new(None));
            let format_measure = format_position.clone();
            let format_click_position = format_position.clone();
            authoring_controls.push(
                div()
                    .relative()
                    .child(
                        self.jump.button(Button::new("studio-format")
                            .label("Format")
                            .disabled(locked || !authoring_available)
                            .on_click(cx.listener(move |studio, _, window, cx| {
                                if let Some(position) = format_click_position.get() {
                                    if let Some(snapshot) =
                                        studio.capture_authoring_snapshot(window, cx)
                                    {
                                        studio.open_authoring_menu(
                                            AuthoringMenuKind::Format,
                                            position,
                                            snapshot,
                                            window,
                                            cx,
                                        );
                                    }
                                }
                            })), "studio-format", "Format", !locked && authoring_available, cx),
                    )
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                format_measure
                                    .set(Some(bounds.origin + point(px(0.), bounds.size.height)));
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h_full(),
                    )
                    .into_any_element(),
            );

            let insert_position = Rc::new(Cell::new(None));
            let insert_measure = insert_position.clone();
            let insert_click_position = insert_position.clone();
            authoring_controls.push(
                div()
                    .relative()
                    .child(
                        self.jump.button(Button::new("studio-insert")
                            .label("Insert")
                            .disabled(locked || !authoring_available)
                            .on_click(cx.listener(move |studio, _, window, cx| {
                                if let Some(position) = insert_click_position.get() {
                                    if let Some(snapshot) =
                                        studio.capture_authoring_snapshot(window, cx)
                                    {
                                        studio.open_authoring_menu(
                                            AuthoringMenuKind::Insert,
                                            position,
                                            snapshot,
                                            window,
                                            cx,
                                        );
                                    }
                                }
                            })), "studio-insert", "Insert", !locked && authoring_available, cx),
                    )
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                insert_measure
                                    .set(Some(bounds.origin + point(px(0.), bounds.size.height)));
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h_full(),
                    )
                    .into_any_element(),
            );
        }
        if table_context.is_some() {
            let table_position = Rc::new(Cell::new(None));
            let table_measure = table_position.clone();
            let table_click_position = table_position.clone();
            authoring_controls.push(
                div()
                    .relative()
                    .child(
                        self.jump.button(Button::new("studio-table")
                            .label("Table")
                            .disabled(locked || !authoring_available)
                            .on_click(cx.listener(move |studio, _, window, cx| {
                                if let Some(position) = table_click_position.get() {
                                    if let Some(snapshot) =
                                        studio.capture_authoring_snapshot(window, cx)
                                    {
                                        studio.open_authoring_menu(
                                            AuthoringMenuKind::Table,
                                            position,
                                            snapshot,
                                            window,
                                            cx,
                                        );
                                    }
                                }
                            })), "studio-table", "Table", !locked && authoring_available, cx),
                    )
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                table_measure
                                    .set(Some(bounds.origin + point(px(0.), bounds.size.height)));
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .top_0()
                        .left_0()
                        .w_full()
                        .h_full(),
                    )
                    .into_any_element(),
            );
        }
        modes = modes.children(authoring_controls);
        let outline = self.outline_view(window, cx);
        let available = if self.popout {
            f32::from(window.viewport_size().width)
        } else {
            self.attached_width
        };
        let rem = f32::from(window.rem_size());
        let stacked = stacked_studio_split(self.mode, available, rem);
        let panes = div()
            .flex()
            .flex_1()
            .min_h_0()
            .min_w_0()
            .gap_2()
            .when(!stacked, |panes| panes.overflow_hidden())
            // Give each stacked pane usable space and let the workspace scroll.
            .when(stacked, |panes| panes.flex_col().flex_none())
            .when(self.mode != ViewMode::Preview, |panes| {
                let mut source = div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .when(stacked, |pane| {
                        let outline_space = if self.outline_expanded { 10.0 * rem } else { 0.0 };
                        pane.h(px(20.0 * rem + outline_space)).flex_none()
                    })
                    .child(Label::new("Markdown source").font_semibold())
                    .child(
                        self.jump.source(Textarea::new(&self.source).flex_1().min_h_0().disabled(locked),
                            &self.source, !locked, cx),
                    );
                if let Some(outline) = outline {
                    source = source.child(outline);
                }
                panes.child(source)
            })
            .when(self.mode != ViewMode::Edit, |panes| {
                let link_receipt = self.preview_link_receipt(cx);
                let link_owner = cx.entity().downgrade();
                panes.child(
                    div()
                        .id("studio-preview-pane")
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_h_0()
                        .min_w_0()
                        .when(stacked, |pane| pane.h(px(20.0 * rem)).flex_none())
                        .track_focus(&self.preview_focus)
                        .tab_index(0)
                        .child(Label::new("Preview"))
                        .child(
                            div()
                                .id("studio-preview-scroll")
                                .flex_1()
                                .min_h_0()
                                .overflow_y_scroll()
                                .track_scroll(&self.preview_scroll)
                                .child(
                                    TextView::new(&self.preview)
                                        .selectable(true)
                                        .image_source({
                                            let images = self.preview_images.clone();
                                            move |destination| {
                                                images
                                                    .get(destination.as_str())
                                                    .cloned()
                                                    .map(gpui_kit::ImageSource::Render)
                                                    .unwrap_or_else(|| {
                                                        gpui_kit::ImageSource::Custom(Arc::new(
                                                            |_, _| None,
                                                        ))
                                                    })
                                            }
                                        })
                                        .markdown_extensions(
                                            MarkdownExtensions::default().raw_html(false),
                                        )
                                        .on_link_click(move |href, event, window, cx| {
                                            let allowed = match event {
                                                ClickEvent::Mouse(click) => matches!(click.up.button, MouseButton::Left | MouseButton::Middle),
                                                ClickEvent::Keyboard(_) => true,
                                                ClickEvent::Touch(click) => !click.long_press,
                                            };
                                            if allowed && let Some(receipt) = &link_receipt {
                                                let href = href.to_string();
                                                let _ = link_owner.update(cx, |studio, cx| {
                                                    studio.open_preview_link(receipt, &href, window, cx);
                                                });
                                            }
                                        }),
                                )
                                .children(self.preview_fences.iter().flat_map(|preview| {
                                    preview.mermaid_fences().iter().enumerate().map(|(index, _)| {
                                        let preview = preview.clone();
                                        self.jump.button(Button::new(("studio-open-diagram", index))
                                            .label(format!("Open Diagram {}", index + 1))
                                            .disabled(locked)
                                            .on_click(cx.listener(move |studio, _, window, cx| {
                                                studio.open_diagram_fence(preview.clone(), index, window, cx);
                                            })), &format!("diagram/{index}"), "Open Diagram", !locked, cx)
                                    })
                                })),
                        ),
                )
            });
        let authoring_menu = self.render_authoring_menu();
        div()
            .id("studio-workspace-scroll")
            .size_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .overflow_y_scroll()
            .track_scroll(&self.workspace_scroll)
            .track_focus(&self.focus)
            .key_context("MarkdownStudioPane")
            .capture_key_down(cx.listener(|studio, event: &KeyDownEvent, window, cx| {
                studio.document_shortcut(event, window, cx);
            }))
            .capture_action(
                cx.listener(|studio, _: &gpui_kit::base::input::Undo, window, cx| {
                    let source = studio.source.read(cx);
                    if studio_popup_owns_keyboard(window)
                        || !source.focus_handle(cx).is_focused(window)
                        || source.has_active_composition()
                    {
                        return;
                    }
                    studio.edit_history(false, window, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|studio, _: &gpui_kit::base::input::Redo, window, cx| {
                    let source = studio.source.read(cx);
                    if studio_popup_owns_keyboard(window)
                        || !source.focus_handle(cx).is_focused(window)
                        || source.has_active_composition()
                    {
                        return;
                    }
                    studio.edit_history(true, window, cx);
                    cx.stop_propagation();
                }),
            )
            .capture_action(
                cx.listener(|studio, _: &gpui_kit::base::input::Escape, window, cx| {
                    if studio_popup_owns_keyboard(window) {
                        return;
                    }
                    if studio.pending() {
                        studio.file_action(
                            FileAction::Resolve(MarkdownTransitionDecision::Cancel),
                            window,
                            cx,
                        );
                    } else {
                        studio.close(window, cx);
                    }
                    cx.stop_propagation();
                }),
            )
            .child(toolbar)
            .child(modes)
            .children(
                self.message
                    .iter()
                    .chain(self.geometry_error.iter())
                    .cloned()
                    .map(Label::new),
            )
            .when_some(prompt, |body, prompt| {
                body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(Label::new(prompt))
                        .child(
                            div().flex().gap_1().children(
                                [
                                    (
                                        "studio-decision-save",
                                        "Save",
                                        MarkdownTransitionDecision::Save,
                                    ),
                                    (
                                        "studio-decision-discard",
                                        "Discard",
                                        MarkdownTransitionDecision::Discard,
                                    ),
                                    (
                                        "studio-decision-cancel",
                                        "Cancel",
                                        MarkdownTransitionDecision::Cancel,
                                    ),
                                ]
                                .into_iter()
                                .map(|(id, label, decision)| {
                                    self.jump.button(Button::new(id)
                                        .label(label)
                                        .disabled(busy || self.export.is_some())
                                        .on_click(cx.listener(move |studio, _, window, cx| {
                                            studio.file_action(
                                                FileAction::Resolve(decision),
                                                window,
                                                cx,
                                            )
                                        })), id, label, !(busy || self.export.is_some()), cx)
                                }),
                            ),
                        ),
                )
            })
            .child(panes)
            .children(authoring_menu)
            .children(publisher)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn studio_header_and_split_use_document_name_and_available_content_width() {
        assert_eq!(super::studio_title(None), "Untitled");
        assert_eq!(super::studio_title(Some(std::path::Path::new("drafts/計画.md"))), "計画.md");
        assert!(super::stack_studio_panes(895., 16.));
        assert!(!super::stack_studio_panes(896., 16.));
        assert!(super::stack_studio_panes(896., 20.));
        assert!(!super::stack_studio_panes(1180., 20.));
        for mode in [super::ViewMode::Edit, super::ViewMode::Preview] {
            assert!(!super::stacked_studio_split(mode, 460., 16.));
        }
        assert!(super::stacked_studio_split(super::ViewMode::Split, 460., 16.));
        assert!(!super::stacked_studio_split(super::ViewMode::Split, 1180., 16.));
    }

    #[test]
    fn markdown_studio_shortcuts_respect_editor_focus_and_modifiers() {
        use super::{studio_shortcut, Modifiers, StudioShortcut};
        let primary = if cfg!(target_os = "macos") {
            Modifiers::command()
        } else {
            Modifiers::control()
        };
        let shifted = Modifiers { shift: true, ..primary };
        for (key, modifiers, expected) in [
            ("n", primary, StudioShortcut::New),
            ("o", primary, StudioShortcut::Open),
            ("s", primary, StudioShortcut::Save),
            ("s", shifted, StudioShortcut::SaveAs),
            ("z", primary, StudioShortcut::Undo),
            ("z", shifted, StudioShortcut::Redo),
            ("y", primary, StudioShortcut::Redo),
        ] {
            assert_eq!(studio_shortcut(key, modifiers, true), Some(expected));
            assert_eq!(studio_shortcut(key, modifiers, false), None);
            assert_eq!(studio_shortcut(key, Modifiers { alt: true, ..modifiers }, true), None);
        }
        assert_eq!(studio_shortcut("w", primary, true), Some(StudioShortcut::Close));
        assert_eq!(studio_shortcut("w", primary, false), Some(StudioShortcut::Close));
        assert_eq!(studio_shortcut("w", shifted, false), None);
        assert_eq!(studio_shortcut("s", Modifiers::default(), true), None);
    }

    use super::{
        FileAction, FileOutcome, InstalledSearchRoute, apply_chosen_path,
        classify_installed_search_command, transition_outcome,
    };
    use multi_launcher::commands::{ActivationSource, Command, DialogCommand, parse_command};
    use multi_launcher::markdown_studio::{MarkdownDocument, MarkdownTransitionDecision};

    #[test]
    fn gesture_markdown_requires_exact_first_stock_row_and_routed_membership() {
        use super::{gesture_markdown_row_current, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        use multi_launcher::plugin::Plugin;
        use multi_launcher::plugins::markdown_studio::MarkdownStudioPlugin;
        use std::collections::{HashMap, HashSet};
        for query in ["markdown studio", "  Markdown Studio\t", "kind:markdown markdown studio"] {
            let (effective, _) = multi_launcher::common::query::split_action_filters(query);
            let row = LauncherSearchResult { action: MarkdownStudioPlugin.search(&effective).remove(0),
                origin: LauncherResultOrigin::Provider("markdown_studio".into()), display_label: None, hide_description: false };
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 3;
            results.actions = vec![row.clone(), row.clone()];
            assert!(gesture_markdown_row_current(&results, query, &row, 3, None, None));
            assert!(!gesture_markdown_row_current(&results, query, &row, 2, None, None));
            assert!(!gesture_markdown_row_current(&results, "markdown studio help", &row, 3, None, None));
            assert!(!gesture_markdown_row_current(&results, query, &row, 3, Some(&HashSet::new()), None));
            let caps = HashMap::from([("markdown_studio".into(), Vec::new())]);
            assert!(!gesture_markdown_row_current(&results, query, &row, 3, None, Some(&caps)));
            let mut forged = row.clone();
            forged.display_label = Some("Other".into());
            assert!(!gesture_markdown_row_current(&results, query, &forged, 3, None, None));
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            results.actions[0] = forged.clone();
            assert!(!gesture_markdown_row_current(&results, query, &forged, 3, None, None));
            forged = row.clone();
            forged.action.action = "markdown:export".into();
            results.actions[0] = forged.clone();
            assert!(!gesture_markdown_row_current(&results, query, &forged, 3, None, None));
        }
    }

    #[test]
    fn gesture_markdown_requires_idle_unblocked_target_and_exact_rollback_owner() {
        use super::{markdown_gesture_popup_allowed, markdown_gesture_restore_current};
        assert!(markdown_gesture_popup_allowed(true, true, true, false, false, false));
        for flags in [(false, true, true, false, false, false), (true, false, true, false, false, false),
            (true, true, false, false, false, false), (true, true, true, true, false, false),
            (true, true, true, false, true, false), (true, true, true, false, false, true)] {
            assert!(!markdown_gesture_popup_allowed(flags.0, flags.1, flags.2, flags.3, flags.4, flags.5));
        }
        assert!(markdown_gesture_restore_current(1, Some(1), true));
        assert!(!markdown_gesture_restore_current(1, Some(2), true));
        assert!(!markdown_gesture_restore_current(1, Some(1), false));
    }

    #[::core::prelude::v1::test]
    fn gesture_markdown_rollback_preserves_a_reused_dirty_document() {
        use super::{markdown_gesture_restore_current, utility_mount};
        use std::sync::{Arc, Mutex};
        let previous = Arc::new(Mutex::new(MarkdownDocument::new()));
        {
            let mut document = previous.lock().unwrap();
            assert!(document.replace_source("# first").unwrap());
            assert!(document.replace_source("# é🦀 draft").unwrap());
        }
        let history = {
            let document = previous.lock().unwrap();
            (document.undo_depth(), document.redo_depth())
        };
        let candidate = previous.clone();
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        owner.retire();
        assert!(markdown_gesture_restore_current(1, Some(1), !mount.is_current()));
        assert!(!markdown_gesture_restore_current(1, Some(2), !mount.is_current()));
        assert!(Arc::ptr_eq(&previous, &candidate));
        let document = previous.lock().unwrap();
        assert!(document.is_dirty());
        assert_eq!(document.source(), Some("# é🦀 draft"));
        assert_eq!((document.undo_depth(), document.redo_depth()), history);
    }

    #[test]
    fn markdown_mount_snapshot_preserves_dirty_unicode_draft_and_selection() {
        use super::MarkdownSourceState;
        let mut document = MarkdownDocument::new();
        assert!(document.replace_source("# é🦀 draft").unwrap());
        let history = document.undo_depth();
        let source = MarkdownSourceState { value: document.source().unwrap().into(), selection: 2..8, reversed: true };
        let destination = source.clone();
        let restored = destination.clone();
        assert_eq!(restored, source);
        assert!(restored.value.is_char_boundary(restored.selection.start));
        assert!(restored.value.is_char_boundary(restored.selection.end));
        assert!(restored.reversed);
        assert!(document.is_dirty());
        assert_eq!(document.source(), Some(restored.value.as_str()));
        assert_eq!(document.undo_depth(), history);
    }

    #[test]
    fn markdown_studio_preview_decodes_only_bounded_document_relative_assets() {
        use multi_launcher::markdown_studio::StudioLocalAssets;

        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("document");
        std::fs::create_dir(&base).unwrap();
        let pixels = image_025::RgbaImage::from_pixel(2, 1, image_025::Rgba([10, 20, 30, 255]));
        pixels.save(base.join("figure.png")).unwrap();
        pixels.save(dir.path().join("outside.png")).unwrap();
        let source = "![Local](figure.png) ![Escape](../outside.png) ![Remote](https://example.test/external.png)";
        let images = StudioLocalAssets::decode_preview(Some(&base), source, || false);
        assert_eq!(images.len(), 1);
        assert_eq!(images[0].0, "figure.png");
        assert_eq!((images[0].1.width, images[0].1.height), (2, 1));
        assert_eq!(&*images[0].1.rgba, pixels.as_raw());
        assert!(StudioLocalAssets::decode_preview(None, source, || false).is_empty());
        assert!(StudioLocalAssets::decode_preview(Some(&base), source, || true).is_empty());
    }

    #[test]
    fn markdown_studio_typed_action_uses_the_installed_dialog_route() {
        let action = multi_launcher::actions::Action {
            label: "Markdown Studio".into(),
            desc: String::new(),
            action: "markdown:studio".into(),
            args: None,
        };
        let invocation = parse_command(action, None, ActivationSource::Click).unwrap();
        assert!(matches!(
            invocation.command,
            Command::Dialog(DialogCommand::MarkdownStudio)
        ));
        assert!(matches!(
            classify_installed_search_command(&invocation.command, ActivationSource::Click),
            Ok(InstalledSearchRoute::MarkdownStudio)
        ));
    }

    #[test]
    fn markdown_studio_picker_defaults_follow_document_and_save_intent() {
        use super::picker_defaults;
        let root = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        let default = Some(root.path().to_path_buf());
        let mut document = MarkdownDocument::new();
        assert_eq!(picker_defaults(&document, FileAction::Open, default.clone()), (default.clone(), None));
        for action in [FileAction::Save, FileAction::SaveAs, FileAction::ResolveSaveAs] {
            assert_eq!(picker_defaults(&document, action, default.clone()), (default.clone(), Some("untitled.md".into())));
        }
        document.replace_source("# Draft").unwrap();
        document.save_as(folder.path().join("saved.md")).unwrap();
        let parent = document.path().unwrap().parent().unwrap().to_path_buf();
        assert_eq!(picker_defaults(&document, FileAction::Open, default.clone()), (Some(parent.clone()), None));
        assert_eq!(picker_defaults(&document, FileAction::SaveAs, default.clone()), (Some(parent), Some("saved.md".into())));
        folder.close().unwrap();
        assert_eq!(picker_defaults(&document, FileAction::Open, default.clone()), (default, None));
        assert_eq!(super::picker_directory(document.path(), Some(root.path().join("missing"))), None);
    }

    #[test]
    fn markdown_studio_dirty_review_identifies_new_and_close() {
        let mut document = MarkdownDocument::new();
        document.replace_source("# Draft").unwrap();
        document.request_new().unwrap();
        assert_eq!(document.pending_transition().unwrap().review_prompt(), "Create a new document?");
        document.resolve_pending(MarkdownTransitionDecision::Cancel).unwrap();
        document.request_close().unwrap();
        assert_eq!(document.pending_transition().unwrap().review_prompt(), "Close Markdown Studio?");
    }

    #[test]
    fn markdown_studio_save_as_continues_a_pending_open_after_writing_the_draft() {
        let temp = tempfile::tempdir().unwrap();
        let candidate = temp.path().join("candidate.md");
        let save_path = temp.path().join("current");
        std::fs::write(&candidate, "# Opened").unwrap();
        let mut document = MarkdownDocument::new();
        document.replace_source("# Draft\nλ").unwrap();
        assert_eq!(
            apply_chosen_path(&mut document, FileAction::Open, candidate.clone()).unwrap(),
            FileOutcome::Cancelled
        );
        assert!(document.pending_transition().is_some());
        assert_eq!(document.pending_transition().unwrap().review_prompt(), "Open another document?");
        assert_eq!(document.source(), Some("# Draft\nλ"));
        assert_eq!(
            transition_outcome(
                document
                    .resolve_pending(MarkdownTransitionDecision::Save)
                    .unwrap()
            ),
            FileOutcome::SaveAsRequired
        );
        assert_eq!(
            apply_chosen_path(&mut document, FileAction::ResolveSaveAs, save_path.clone()).unwrap(),
            FileOutcome::Changed
        );
        assert_eq!(
            std::fs::read_to_string(save_path.with_extension("md")).unwrap(),
            "# Draft\nλ"
        );
        assert_eq!(document.path(), Some(candidate.as_path()));
        assert_eq!(document.source(), Some("# Opened"));
        assert!(!document.is_dirty());
    }
}

impl RootWindow {
    pub(super) fn gesture_markdown_open_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> bool {
        !self.plugin_membership_uncertain && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "markdown_studio")
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_markdown_row_current(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_markdown(&mut self, receipt: gesture_query::GestureMarkdownOpenReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        if !receipt.current(self, cx) || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || checked_native_window(window).ok().flatten() != Some(native) || current_foreground_identity() != Some(native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(Some(&focus), window, cx)
            || !json_utility::native_host_current(&self.root_visibility,
                self.root_visibility.request_revision.load(Ordering::Acquire), Some(native), false) { return; }
        let source = utility_host::ColdUtilityOrigin { host: window.window_handle(), native, focus: focus.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire) };
        let existing = self.markdown_studio.clone();
        if let Some(popup) = &self.markdown_studio_popup {
            let (Some(view), Some(target)) = (existing, popup.native) else { return; };
            let state = view.read(cx);
            if state.rehosting || !state.gesture_idle(cx) || !state.mounted(popup.window.window_id(), true) { return; }
            let mount = state.mount.clone();
            let popup_window = popup.window;
            let target_current = update_kit_window_content(popup_window, &view, cx, |view, window, cx|
                markdown_gesture_popup_current(view, &mount, target, window, cx)).unwrap_or(false);
            if !target_current || !receipt.current(self, cx)
                || !self.markdown_studio.as_ref().is_some_and(|v| v.entity_id() == view.entity_id())
                || !self.markdown_studio_popup.as_ref().is_some_and(|p| p.window.window_id() == popup_window.window_id() && p.native == Some(target))
                || self.native_window != Some(native) || checked_native_window(window).ok().flatten() != Some(native)
                || current_foreground_identity() != Some(native.identity) || !window.is_window_active()
                || window.has_active_dialog(cx) || window.has_active_prompt() || self.root_menu_or_dialog_open(&window.context_stack())
                || !focus.is_focused(window) || !self.external_owner_is_current(Some(&focus), window, cx) { return; }
            let Some(permit) = self.restart_admission.admit() else { return; };
            if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
                && receipt.claim_admitted()) != Some(true) { return; }
            let guard = Arc::new(AtomicU64::new(1));
            let source_dialog_clear = !window.has_active_dialog(cx);
            let source_window: &Window = &*window;
            let app: &App = &*cx;
            if !source_dialog_clear || !activate_for_secondary_window_if(&guard, 1, target, Some(native.identity), &||
                mount.is_current() && receipt.current(self, app) && !source_window.has_active_prompt()
                    && !self.root_menu_or_dialog_open(&source_window.context_stack()) && focus.is_focused(source_window)
                    && self.external_owner_is_current(Some(&focus), source_window, app)) { return; }
            let root = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                let current = root.update(cx, |root, cx| receipt.current(root, cx) && root.markdown_source_retained(&source, cx)
                    && root.markdown_studio.as_ref().is_some_and(|v| v.entity_id() == view.entity_id())
                    && root.markdown_studio_popup.as_ref().is_some_and(|p| p.window.window_id() == popup_window.window_id() && p.native == Some(target)))
                    .unwrap_or(false);
                if !current || !mount.is_current() || current_foreground_identity() != Some(target.identity) { return; }
                let _ = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                    if markdown_gesture_popup_current(view, &mount, target, window, cx) && window.is_window_active()
                        && current_foreground_identity() == Some(target.identity) { view.focus_host(window, cx); }
                });
            }).detach();
            return;
        }
        if existing.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.rehosting || view.gesture_open.is_some() || !view.gesture_idle(cx)
                || (view.open && !view.mounted(window.window_handle().window_id(), false))
        }) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
            && receipt.claim_admitted()) != Some(true) { return; }
        if let Some(view) = existing.as_ref().filter(|view| view.read(cx).open) {
            view.update(cx, |view, cx| view.focus_host(window, cx));
            self.raise_markdown_studio_workspace(window, cx);
            cx.notify();
            return;
        }
        let popout = multi_launcher::settings::UtilityToolKey::parse(KEY).ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout));
        let retained = existing.as_ref().is_some_and(|view| view.read(cx).document.as_ref().and_then(|doc| doc.source()).is_some());
        let view = if retained { existing.as_ref().unwrap().clone() } else {
            let root = cx.weak_entity();
            let admission = self.restart_admission.clone();
            cx.new(|cx| Studio::new(root, admission, Some(native), window, cx))
        };
        if retained {
            view.update(cx, |view, cx| {
                view.open = true;
                view.popout = false;
                view.preview_work.reopen();
                view.replace_mount(source.host, Some(native), window, cx);
            });
        }
        self.markdown_studio = Some(view.clone());
        if !popout {
            self.raise_markdown_studio_workspace(window, cx);
            view.update(cx, |view, cx| view.focus_host(window, cx));
            cx.notify();
            return;
        }
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let mount = view.update(cx, |view, cx| {
            view.rehosting = true;
            view.provisional_open = Some(ProvisionalMarkdownOpen { owner: cx.entity().entity_id(), previous: existing, mount: view.mount.clone() });
            view.gesture_open = Some(GestureMarkdownOpen { receipt, source: source.clone(), focus_lease: lease, _focus_guard: focus_guard });
            view.mount.clone()
        });
        // The caller still leases the root Window. The cold host checks that
        // window through its handle, so defer until the caller releases it.
        cx.spawn(async move |root, cx| {
            let _permit = permit;
            let _ = root.update(cx, |root, cx| {
                let current = mount.is_current() && root.markdown_studio_popup.is_none()
                    && root.markdown_studio.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
                    && source.host.update(cx, |_, window, app| {
                        let modal = window.has_active_dialog(app);
                        let studio = view.read(app);
                        studio.rehosting && studio.mounted(source.host.window_id(), false) && studio.native == Some(source.native)
                            && mount.matches(&studio.mount)
                            && studio.provisional_open.as_ref().is_some_and(|open| open.owner == view.entity_id() && open.mount.matches(&mount))
                            && studio.gesture_open.is_some() && studio.gesture_source_current(root, window, app, modal)
                    }).unwrap_or(false);
                if current {
                    root.start_hosted_rehost::<Studio>(true, None, mount.clone(), None, Some(source), cx);
                }
                view.update(cx, |studio, cx| {
                    if mount.is_current() && mount.matches(&studio.mount) && !studio.popout
                        && studio.provisional_open.as_ref().is_some_and(|open| open.owner == cx.entity().entity_id() && open.mount.matches(&mount))
                        && (!current || !studio.rehosting) {
                        studio.rehosting = false;
                        studio.rollback_gesture_open(cx);
                    }
                });
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn open_markdown_studio(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced() {
            return;
        }
        if let Some(view) = self
            .markdown_studio
            .clone()
            .filter(|view| view.read(cx).open)
        {
            if let Some(popup) = self.markdown_studio_popup.as_ref() {
                let host = popup.window;
                let _ = host.update(cx, |_, window, cx| {
                    window.activate_window();
                    view.update(cx, |studio, cx| studio.focus_host(window, cx));
                });
            } else {
                self.raise_markdown_studio_workspace(window, cx);
            }
            return;
        }
        let root = cx.weak_entity();
        let admission = self.restart_admission.clone();
        let native = self.native_window;
        let view = cx.new(|cx| Studio::new(root, admission, native, window, cx));
        self.markdown_studio = Some(view.clone());
        self.raise_markdown_studio_workspace(window, cx);
        let remembered = multi_launcher::settings::UtilityToolKey::parse(KEY)
            .ok()
            .is_some_and(|key| {
                self.utility_presentations.preference(key)
                    == Some(multi_launcher::settings::RememberedPresentation::Popout)
            });
        if remembered {
            window.defer(cx, move |window, app| {
                view.update(app, |studio, cx| studio.request_rehost(true, window, cx));
            });
        }
        cx.notify();
    }

    pub(super) fn focus_markdown_studio_dock(
        &mut self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.markdown_studio.clone() else {
            return false;
        };
        if !view
            .read(cx)
            .accepts_dock(receipt, window.window_handle().window_id())
        {
            return false;
        }
        self.raise_markdown_studio_workspace(window, cx);
        view.update(cx, |view, cx| view.focus_host(window, cx));
        true
    }

    pub(super) fn markdown_studio_blocks_close(&self, cx: &App) -> bool {
        self.markdown_studio
            .as_ref()
            .is_some_and(|view| view.read(cx).blocks_root_close(cx))
    }

    pub(super) fn studio_focus_is_active(&self, window: &Window, cx: &App) -> bool {
        self.markdown_studio
            .as_ref()
            .is_some_and(|view| view.read(cx).owns_focus(window, cx))
    }

    pub(super) fn shutdown_markdown_studio(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = self.markdown_studio.take() {
            view.update(cx, |studio, cx| studio.shutdown(cx));
        }
        self.floating_workspace.unmount(FLOATING_KEY);
    }
}
