use super::*;

pub(super) const ACTIONS_FILE: &str = "actions.json";
type CatalogAction = multi_launcher::actions::Action;

pub(super) const FLOATING_KEY: floating_workspace::FloatingWindowKey =
    floating_workspace::FloatingWindowKey::AppEditor;
pub(super) const FLOATING_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 820.0,
    height: 600.0,
};
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 560.0,
    height: 360.0,
};
pub(super) const FLOATING_MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 8192.0,
    height: 8192.0,
};
pub(super) const FORM_FLOATING_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 620.0,
    height: 460.0,
};
pub(super) const FORM_FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 420.0,
    height: 300.0,
};
pub(super) const FORM_FLOATING_MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 8192.0,
    height: 8192.0,
};
pub(super) const FLOATING_TITLE_HEIGHT: f32 = 36.0;

fn floating_mount_identity(receipt: &utility_mount::MountReceipt) -> floating_workspace::MountIdentity {
    floating_workspace::MountIdentity {
        generation: receipt.generation(),
        session_epoch: receipt.owner_identity(),
    }
}

fn form_window_id(receipt: &utility_mount::MountReceipt) -> floating_workspace::AppEditorFormWindowId {
    floating_workspace::AppEditorFormWindowId(
        receipt.owner_identity(),
        receipt.generation(),
    )
}

fn form_window_key(receipt: &utility_mount::MountReceipt) -> floating_workspace::FloatingWindowKey {
    floating_workspace::FloatingWindowKey::AppEditorForm(form_window_id(receipt))
}

fn app_editor_mount_matches(
    current: Option<&utility_mount::MountReceipt>,
    expected: floating_workspace::MountIdentity,
) -> bool {
    current.is_some_and(|receipt| {
        receipt.is_current() && floating_mount_identity(receipt) == expected
    })
}

fn app_editor_frame_rect(
    mut rect: floating_workspace::FittedFloatingRect,
    collapsed: bool,
) -> floating_workspace::FittedFloatingRect {
    if collapsed {
        rect.fitted.height = FLOATING_TITLE_HEIGHT;
    }
    rect
}

pub(super) struct CatalogSnapshot {
    pub(super) rows: Vec<CatalogAction>,
    verified_folders: Vec<CatalogAction>,
}

impl CatalogSnapshot {
    pub(super) fn from_rows(rows: Vec<CatalogAction>) -> Self {
        let verified_folders = super::saved_folder::verified_actions(&rows);
        Self { rows, verified_folders }
    }
}


fn catalog_filter(filter: &str) -> String {
    if filter.trim().is_empty() {
        String::new()
    } else {
        filter.to_lowercase()
    }
}

fn catalog_matches(action: &CatalogAction, query: &str) -> bool {
    query.is_empty()
        || action.label.to_lowercase().contains(query)
        || action.desc.to_lowercase().contains(query)
        || action.action.to_lowercase().contains(query)
}

fn indexed_match_ordinals(actions: &[CatalogAction], filter: &str) -> Vec<usize> {
    actions.iter().enumerate()
        .filter_map(|(index, action)| catalog_matches(action, filter).then_some(index))
        .collect()
}

#[derive(Default)]
struct CatalogReads {
    revision: u64,
    pending: Option<u64>,
}

impl CatalogReads {
    fn invalidate(&mut self) {
        self.revision = self.revision.wrapping_add(1).max(1);
        self.pending = None;
    }

    fn begin(&mut self) -> u64 {
        self.invalidate();
        self.pending = Some(self.revision);
        self.revision
    }

    fn finish(&mut self, receipt: u64) -> bool {
        if self.pending != Some(receipt) {
            return false;
        }
        self.pending = None;
        true
    }
}

pub(super) const APP_WRITE_CLOSE_STATUS: &str =
    "Wait for the App Editor save to finish before closing Multi Launcher.";
pub(super) const APP_WRITE_RESTART_STATUS: &str =
    "Wait for the App Editor save to finish before restarting in egui.";
pub(super) const APP_PICKER_STATUS: &str = "Wait for the App Editor file picker to finish.";
pub(super) const APP_EDIT_READ_STATUS: &str = "Wait for the selected app to finish loading before continuing.";
pub(super) const APP_DRAFT_RESTART_STATUS: &str =
    "Save or Cancel the App Editor draft before restarting in egui.";

enum AppWriteError {
    Stale,
    Message(String),
}

fn checked_action_error(error: multi_launcher::actions::CheckedActionError) -> AppWriteError {
    match error {
        multi_launcher::actions::CheckedActionError::StaleTarget => AppWriteError::Stale,
        multi_launcher::actions::CheckedActionError::Store(error) => {
            AppWriteError::Message(format!("Could not save app changes: {error:#}"))
        }
    }
}

fn clear_app_diagnostic(status: &mut Option<String>) {
    if matches!(
        status.as_deref(),
        Some(APP_WRITE_CLOSE_STATUS | APP_WRITE_RESTART_STATUS | APP_DRAFT_RESTART_STATUS | APP_PICKER_STATUS | APP_EDIT_READ_STATUS)
    ) {
        *status = None;
    }
}

pub(super) struct AppEditorState {
    pub(super) open: bool,
    mount_owner: utility_mount::MountOwner,
    mount: Option<utility_mount::MountReceipt>,
    collapsed: bool,
    body_scroll: ScrollHandle,
    form_mount_owner: utility_mount::MountOwner,
    form_mount: Option<utility_mount::MountReceipt>,
    draft: Option<AddAppDraft>,
    filter: Option<Entity<InputState>>,
    filter_subscription: Option<Subscription>,
    catalog: Arc<[CatalogAction]>,
    catalog_revision: u64,
    catalog_stale: bool,
    catalog_error: Option<String>,
    reads: CatalogReads,
    catalog_list: ListState,
    saved_group_focus: FocusHandle,
    indexed_actions: Arc<Vec<CatalogAction>>,
    indexed_generation: u64,
    indexed_matches: Arc<Vec<usize>>,
    indexed_filter: String,
    status: Option<String>,
    writes: AddAppWrites,
    picker: AddAppWrites,
    browse_focus: FocusHandle,
    picker_lease: Option<Arc<AtomicBool>>,
    pub(super) sheet_lease: Option<Arc<AtomicBool>>,
    picker_guard: Option<Subscription>,
    owner_focus: FocusHandle,
    new_focus: FocusHandle,
    arguments_focus: FocusHandle,
    resize_focus: FocusHandle,
    form_focus: FocusHandle,
    form_resize_focus: FocusHandle,
    return_focus: Option<FocusHandle>,
}

#[derive(Default)]
struct AddAppWrites {
    pending: Option<u64>,
    next: u64,
}

impl AddAppWrites {
    fn begin(&mut self) -> Option<u64> {
        if self.pending.is_some() {
            return None;
        }
        self.next = self.next.wrapping_add(1).max(1);
        self.pending = Some(self.next);
        self.pending
    }

    fn finish(&mut self, receipt: u64) -> bool {
        if self.pending != Some(receipt) {
            return false;
        }
        self.pending = None;
        true
    }
}

fn selected_path_text(path: &std::path::Path) -> Option<&str> {
    path.to_str().filter(|value| !value.contains(['\r', '\n']))
}

fn picker_may_apply(open: bool, current_draft: bool, current_host: bool, selected: bool) -> bool {
    open && current_draft && current_host && selected
}

#[derive(Clone)]
struct CatalogSelection {
    revision: u64,
    index: usize,
    original: CatalogAction,
}

impl CatalogSelection {
    fn target(
        &self,
        catalog: &[CatalogAction],
        revision: u64,
        stale: bool,
    ) -> Option<multi_launcher::actions::CustomActionRowTarget> {
        if stale || revision != self.revision || catalog.get(self.index) != Some(&self.original) {
            return None;
        }
        multi_launcher::actions::custom_action_row_target(catalog, self.index)
    }
}

#[derive(Clone)]
enum DraftMode {
    Add,
    Edit(multi_launcher::actions::CustomActionRowTarget),
}

#[derive(Clone)]
enum AppDraftField {
    Single(Entity<InputState>),
    Multiline(Entity<TextareaState>),
}

impl AppDraftField {
    fn new(value: &str, window: &mut Window, cx: &mut Context<RootWindow>) -> Self {
        if value.contains(['\r', '\n']) {
            Self::Multiline(cx.new(|cx| {
                TextareaState::new(window, cx)
                    .default_value(value.to_owned())
                    .auto_grow(1, 3)
                    .submit_on_enter(true)
            }))
        } else {
            Self::Single(cx.new(|cx| InputState::new(window, cx).default_value(value.to_owned())))
        }
    }

    fn entity_id(&self) -> EntityId {
        match self {
            Self::Single(input) => input.entity_id(),
            Self::Multiline(input) => input.entity_id(),
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self {
            Self::Single(input) => input.focus_handle(cx),
            Self::Multiline(input) => input.focus_handle(cx),
        }
    }

    fn value(&self, cx: &App) -> String {
        match self {
            Self::Single(input) => input.read(cx).value().to_string(),
            Self::Multiline(input) => input.read(cx).value().to_string(),
        }
    }

    fn render(&self, label: &'static str, pending: bool) -> AnyElement {
        match self {
            Self::Single(input) => Input::new(input)
                .disabled(pending)
                .aria_label(label)
                .into_any_element(),
            Self::Multiline(input) => Textarea::new(input)
                .aria_label(label)
                .tab_index(0)
                .readonly(pending)
                .into_any_element(),
        }
    }
}

struct AddAppDraft {
    mode: DraftMode,
    baseline: AddAppSnapshot,
    label: AppDraftField,
    description: AppDraftField,
    path: AppDraftField,
    args: AppDraftField,
    show_args: bool,
    collapsed: bool,
    scroll: ScrollHandle,
    _focus_subscriptions: Vec<Subscription>,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct AddAppSnapshot {
    pub(super) label: String,
    pub(super) description: String,
    pub(super) path: String,
    pub(super) show_args: bool,
    pub(super) args: String,
}

impl AppEditorState {
    pub(super) fn new(cx: &mut Context<RootWindow>) -> Self {
        let saved_group_focus = cx.focus_handle();
        let catalog_list = ListState::new(1, ListAlignment::Top, px(800.0));
        catalog_list.splice_focusable(0..1, [Some(saved_group_focus.clone())]);
        Self {
            open: false,
            mount_owner: utility_mount::MountOwner::default(),
            mount: None,
            collapsed: false,
            body_scroll: ScrollHandle::new(),
            form_mount_owner: utility_mount::MountOwner::default(),
            form_mount: None,
            draft: None,
            filter: None,
            filter_subscription: None,
            catalog: Arc::from([]),
            catalog_revision: 0,
            catalog_stale: false,
            catalog_error: None,
            reads: CatalogReads::default(),
            catalog_list,
            saved_group_focus,
            indexed_actions: Arc::new(Vec::new()),
            indexed_generation: 0,
            indexed_matches: Arc::new(Vec::new()),
            indexed_filter: String::new(),
            status: None,
            writes: AddAppWrites::default(),
            picker: AddAppWrites::default(),
            browse_focus: cx.focus_handle(),
            picker_lease: None,
            sheet_lease: None,
            picker_guard: None,
            owner_focus: cx.focus_handle(),
            new_focus: cx.focus_handle(),
            arguments_focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            form_focus: cx.focus_handle(),
            form_resize_focus: cx.focus_handle(),
            return_focus: None,
        }
    }

    fn attach_mount(&mut self) -> floating_workspace::MountIdentity {
        let receipt = self.mount_owner.attach();
        let identity = floating_mount_identity(&receipt);
        self.mount = Some(receipt);
        identity
    }

    fn attach_form_mount(
        &mut self,
    ) -> (
        floating_workspace::FloatingWindowKey,
        floating_workspace::MountIdentity,
    ) {
        let receipt = self.form_mount_owner.attach();
        let key = form_window_key(&receipt);
        let identity = floating_mount_identity(&receipt);
        self.form_mount = Some(receipt);
        (key, identity)
    }

    pub(super) fn floating_mount_identity(&self) -> Option<floating_workspace::MountIdentity> {
        self.mount
            .as_ref()
            .filter(|receipt| receipt.is_current())
            .map(floating_mount_identity)
    }

    pub(super) fn is_current_mount(&self, expected: floating_workspace::MountIdentity) -> bool {
        self.open && app_editor_mount_matches(self.mount.as_ref(), expected)
    }

    pub(super) fn current_form_mount(
        &self,
    ) -> Option<(
        floating_workspace::FloatingWindowKey,
        floating_workspace::MountIdentity,
    )> {
        let receipt = self.form_mount.as_ref()?;
        (self.open && self.draft.is_some() && receipt.is_current())
            .then(|| (form_window_key(receipt), floating_mount_identity(receipt)))
    }

    pub(super) fn is_current_form_mount(
        &self,
        key: floating_workspace::FloatingWindowKey,
        expected: floating_workspace::MountIdentity,
    ) -> bool {
        self.current_form_mount() == Some((key, expected))
    }

    fn retire_form_mount(&mut self) -> Option<floating_workspace::FloatingWindowKey> {
        let key = self.form_mount.as_ref().map(form_window_key);
        self.form_mount_owner.retire();
        self.form_mount = None;
        key
    }

    pub(super) fn owns_floating_focus(&self, window: &Window, cx: &App) -> bool {
        self.owner_focus.contains_focused(window, cx) || self.resize_focus.is_focused(window)
    }

    pub(super) fn owns_form_focus(&self, window: &Window, cx: &App) -> bool {
        self.form_focus.contains_focused(window, cx)
            || self.form_resize_focus.is_focused(window)
    }

    pub(super) fn focus_default(&self, window: &mut Window, cx: &mut Context<RootWindow>) {
        if self.collapsed {
            self.owner_focus.focus(window, cx);
        } else if self.draft.is_some() {
            if let Some(filter) = &self.filter {
                filter.focus_handle(cx).focus(window, cx);
            } else {
                self.owner_focus.focus(window, cx);
            }
        } else {
            self.new_focus.focus(window, cx);
        }
    }

    pub(super) fn focus_form_default(
        &self,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) {
        if self.draft.as_ref().is_some_and(|draft| draft.collapsed) {
            self.form_focus.focus(window, cx);
        } else if let Some(draft) = &self.draft {
            draft.label.focus_handle(cx).focus(window, cx);
        }
    }

    fn focus_after_draft(
        &self,
        was_add: bool,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) {
        if !self.collapsed && !was_add && let Some(filter) = &self.filter {
            filter.focus_handle(cx).focus(window, cx);
        } else {
            self.focus_default(window, cx);
        }
    }

    pub(super) fn ensure_floating_focus(
        &self,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) {
        if !self.owns_floating_focus(window, cx) {
            self.focus_default(window, cx);
        }
    }

    pub(super) fn ensure_form_focus(
        &self,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) {
        if !self.owns_form_focus(window, cx) {
            self.focus_form_default(window, cx);
        }
    }

    pub(super) fn focus_resize_handle(&self, window: &mut Window, cx: &mut Context<RootWindow>) {
        self.resize_focus.focus(window, cx);
    }

    pub(super) fn resize_handle_is_focused(&self, window: &Window) -> bool {
        self.resize_focus.is_focused(window)
    }

    pub(super) fn focus_form_resize_handle(
        &self,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) {
        self.form_resize_focus.focus(window, cx);
    }

    pub(super) fn form_resize_handle_is_focused(&self, window: &Window) -> bool {
        self.form_resize_focus.is_focused(window)
    }

    fn retire_mount(&mut self) {
        self.mount_owner.retire();
        self.mount = None;
    }

    pub(super) fn restart_blocker(&self, cx: &App) -> Option<&'static str> {
        if self.sheet_lease.is_some() { return Some(APP_EDIT_READ_STATUS); }
        if self.picker.pending.is_some() { return Some(APP_PICKER_STATUS); }
        if self.write_pending() {
            return Some(APP_WRITE_RESTART_STATUS);
        }
        let draft = self.draft.as_ref()?;
        (self.snapshot(cx).as_ref() != Some(&draft.baseline)).then_some(APP_DRAFT_RESTART_STATUS)
    }

    pub(super) fn set_index(&mut self, generation: u64, actions: Arc<Vec<CatalogAction>>) {
        let old_count = self.catalog_list.item_count();
        self.indexed_generation = generation;
        self.indexed_actions = actions;
        self.indexed_matches = Arc::new(indexed_match_ordinals(&self.indexed_actions, &self.indexed_filter));
        self.catalog_list.splice(1..old_count, self.indexed_matches.len());
    }

    fn set_indexed_filter(&mut self, filter: &str) {
        let filter = catalog_filter(filter);
        if self.indexed_filter != filter {
            self.indexed_filter = filter;
            self.rebuild_indexed_matches();
        }
    }

    fn reset_catalog_list(&self) {
        self.catalog_list.reset(1 + self.indexed_matches.len());
        self.catalog_list.splice_focusable(0..1, [Some(self.saved_group_focus.clone())]);
    }

    fn rebuild_indexed_matches(&mut self) {
        self.indexed_matches = Arc::new(indexed_match_ordinals(&self.indexed_actions, &self.indexed_filter));
        self.reset_catalog_list();
    }

    fn publish_catalog(&mut self, rows: Vec<CatalogAction>) {
        if self.catalog_stale {
            self.status = None;
        }
        self.catalog_revision = self.catalog_revision.wrapping_add(1).max(1);
        self.catalog = rows.into();
        self.catalog_list.remeasure_items(0..1);
        self.catalog_stale = false;
        self.catalog_error = None;
    }

    fn target(
        &self,
        selection: &CatalogSelection,
    ) -> Option<multi_launcher::actions::CustomActionRowTarget> {
        selection.target(&self.catalog, self.catalog_revision, self.catalog_stale)
    }

    fn is_current_draft(&self, id: EntityId) -> bool {
        self.open
            && !self.operation_pending()
            && self
                .draft
                .as_ref()
                .is_some_and(|draft| draft.label.entity_id() == id)
    }

    pub(super) fn drop_draft_id(&self) -> Option<EntityId> {
        self.draft.as_ref().map(|draft| draft.label.entity_id())
    }

    pub(super) fn external_drop_safe(&self) -> bool { !self.operation_pending() }
    pub(super) fn accepts_external_drop(&self) -> bool {
        self.draft.is_none() && self.external_drop_safe()
    }

    pub(super) fn write_pending(&self) -> bool {
        self.writes.pending.is_some() || self.picker.pending.is_some()
    }
    pub(super) fn operation_pending(&self) -> bool {
        self.write_pending() || self.sheet_lease.is_some()
    }

    pub(super) fn owns_focus_for_escape(&self, window: &Window, cx: &App) -> bool {
        self.owns_floating_focus(window, cx) || self.owns_form_focus(window, cx)
    }
    pub(super) fn close_wait_status(&self) -> &'static str {
        if self.sheet_lease.is_some() { APP_EDIT_READ_STATUS } else if self.picker.pending.is_some() { APP_PICKER_STATUS } else { APP_WRITE_CLOSE_STATUS }
    }

    pub(super) fn revoke_picker_prelaunch(&mut self) {
        if let Some(lease) = &self.picker_lease { lease.store(false, Ordering::Release); }
    }
    pub(super) fn revoke_sheet_handoff(&mut self) {
        if let Some(lease) = &self.sheet_lease { lease.store(false, Ordering::Release); }
    }

    fn begin_write(&mut self) -> Option<u64> {
        let receipt = self.writes.begin()?;
        self.reads.invalidate();
        self.status = Some("Saving app changes...".to_owned());
        Some(receipt)
    }

    fn finish_write(
        &mut self,
        receipt: u64,
        result: Result<CatalogSnapshot, AppWriteError>,
    ) -> bool {
        if !self.writes.finish(receipt) {
            return false;
        }
        match result {
            Ok(snapshot) => {
                self.reads.invalidate();
                self.publish_catalog(snapshot.rows);
                self.draft = None;
                self.status = None;
            }
            Err(AppWriteError::Stale) => {
                self.catalog_stale = true;
                self.status =
                    Some("App selection is stale. Cancel or refresh and select it again.".into());
            }
            Err(AppWriteError::Message(error)) => self.status = Some(error),
        }
        true
    }

    pub(super) fn snapshot(&self, cx: &App) -> Option<AddAppSnapshot> {
        let draft = self.draft.as_ref()?;
        Some(AddAppSnapshot {
            label: draft.label.value(cx),
            description: draft.description.value(cx),
            path: draft.path.value(cx),
            show_args: draft.show_args,
            args: draft.args.value(cx),
        })
    }
}

impl RootWindow {
    pub(super) fn install_sheet_app_edit(
        &mut self,
        snapshot: CatalogSnapshot,
        index: usize,
        action: Action,
        target: multi_launcher::actions::CustomActionRowTarget,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.app_editor.accepts_external_drop()
            || snapshot.rows.get(index) != Some(&action)
            || multi_launcher::actions::custom_action_row_target(&snapshot.rows, index).as_ref()
                != Some(&target)
        {
            return;
        }
        self.open_app_editor_with_focus(Some(focus), false, false, window, cx);
        self.app_editor.reads.invalidate();
        self.app_editor.publish_catalog(snapshot.rows);
        let selection = CatalogSelection {
            revision: self.app_editor.catalog_revision,
            index,
            original: action,
        };
        self.edit_app(selection, window, cx);
        self.publish_app_editor_search_actions(snapshot.verified_folders, window, cx);
    }
    /// The menu route supplies its live origin before dismissing the menu.
    pub(super) fn open_app_editor(
        &mut self,
        origin: Option<FocusHandle>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.external_drop.revoke();
        self.open_app_editor_with_focus(origin, true, true, window, cx);
    }

    fn open_app_editor_with_focus(&mut self, origin: Option<FocusHandle>, focus: bool, refresh: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(lease) = &self.app_editor.sheet_lease { lease.store(false, Ordering::Release); }
        if self.restart_admission.is_fenced() {
            return;
        }
        if !self.app_editor.open {
            self.app_editor.return_focus =
                origin.filter(|focus| self.focus_handle.contains(focus, window));
            self.app_editor.open = true;
            let mount = self.app_editor.attach_mount();
            self.floating_workspace.mount(FLOATING_KEY, mount);
            if self.app_editor.filter.is_none() {
                let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter apps"));
                let subscription = cx.subscribe(&filter, |root, source, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change)
                        && root
                            .app_editor
                            .filter
                            .as_ref()
                            .is_some_and(|filter| *filter == source)
                    {
                        let value = source.read(cx).value().to_string();
                        root.app_editor.set_indexed_filter(&value);
                        cx.notify();
                    }
                });
                self.app_editor.filter = Some(filter);
                self.app_editor.filter_subscription = Some(subscription);
            }
            if refresh { self.refresh_app_catalog(window, cx); }
        } else if self.app_editor.floating_mount_identity().is_some() {
            self.floating_workspace.raise(FLOATING_KEY);
        }
        if focus {
            self.app_editor.focus_default(window, cx);
        }
        cx.notify();
    }

    pub(super) fn open_dropped_app_draft(&mut self, path: &str, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.app_editor.accepts_external_drop() || path.contains(['\r', '\n']) { return; }
        self.open_app_editor_with_focus(None, false, true, window, cx);
        self.open_app_draft_with_focus(DraftMode::Add, None, focus, window, cx);
        if let Some(draft) = &self.app_editor.draft {
            if let AppDraftField::Single(input) = &draft.path {
                input.update(cx, |input, cx| input.set_value(path.to_owned(), window, cx));
            }
        }
        cx.notify();
    }

    fn publish_app_editor_search_actions(&mut self, verified_folders: Vec<CatalogAction>, _window: &mut Window, cx: &mut Context<Self>) {
        self.publish_saved_search_actions(self.app_editor.catalog.to_vec(), verified_folders, cx);
    }

    fn refresh_app_catalog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.app_editor.open || self.app_editor.operation_pending() {
            return;
        }
        let receipt = self.app_editor.reads.begin();
        let task = cx.background_executor().spawn(async move {
            multi_launcher::actions::load_actions(ACTIONS_FILE)
                .map(CatalogSnapshot::from_rows)
                .map_err(|error| format!("Could not load app catalog: {error:#}"))
        });
        let root = cx.entity().downgrade();
        let window_handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = window_handle.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    if root.app_editor.open && root.app_editor.reads.finish(receipt) {
                        match result {
                            Ok(snapshot) => {
                                root.app_editor.publish_catalog(snapshot.rows);
                                root.publish_app_editor_search_actions(snapshot.verified_folders, window, cx);
                            }
                            Err(error) => root.app_editor.catalog_error = Some(error),
                        }
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }

    fn new_app_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open_app_draft(DraftMode::Add, None, window, cx);
    }

    fn edit_app(
        &mut self,
        selection: CatalogSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.app_editor.open
            || self.app_editor.operation_pending()
            || self.app_editor.draft.is_some()
        {
            return;
        }
        let Some(target) = self.app_editor.target(&selection) else {
            self.app_editor.status =
                Some("App selection is stale. Refresh and select it again.".into());
            cx.notify();
            return;
        };
        self.open_app_draft(
            DraftMode::Edit(target),
            Some(selection.original),
            window,
            cx,
        );
    }

    fn open_app_draft(
        &mut self,
        mode: DraftMode,
        original: Option<CatalogAction>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.external_drop.revoke();
        self.open_app_draft_with_focus(mode, original, true, window, cx);
    }

    fn open_app_draft_with_focus(&mut self, mode: DraftMode, original: Option<CatalogAction>, focus: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !self.app_editor.open
            || self.restart_admission.is_fenced()
            || self.app_editor.operation_pending()
            || self.app_editor.draft.is_some()
        {
            return;
        }
        let baseline = original
            .map(|row| AddAppSnapshot {
                label: row.label,
                description: row.desc,
                path: row.action,
                show_args: row.args.is_some(),
                args: row.args.unwrap_or_default(),
            })
            .unwrap_or(AddAppSnapshot {
                label: String::new(),
                description: String::new(),
                path: String::new(),
                show_args: false,
                args: String::new(),
            });
        let label = AppDraftField::new(&baseline.label, window, cx);
        let description = AppDraftField::new(&baseline.description, window, cx);
        let path = AppDraftField::new(&baseline.path, window, cx);
        let args = AppDraftField::new(&baseline.args, window, cx);
        let scroll = ScrollHandle::new();
        let draft_id = label.entity_id();
        let handles = [
            label.focus_handle(cx),
            description.focus_handle(cx),
            path.focus_handle(cx),
            self.app_editor.arguments_focus.clone(),
            args.focus_handle(cx),
        ];
        let mut subscriptions: Vec<Subscription> = handles
            .iter()
            .enumerate()
            .map(|(index, handle)| {
                cx.on_focus(handle, window, move |root, window, cx| {
                    if window.is_window_active() && root.app_editor.is_current_draft(draft_id) {
                        if let Some(draft) = &root.app_editor.draft {
                            draft.scroll.scroll_to_item(index);
                            cx.notify();
                        }
                    }
                })
            })
            .collect();
        subscriptions.push(cx.on_focus(&self.app_editor.browse_focus, window, move |root, window, cx| {
            if window.is_window_active() && root.app_editor.is_current_draft(draft_id) {
                if let Some(draft) = &root.app_editor.draft { draft.scroll.scroll_to_item(2); }
                cx.notify();
            }
        }));
        let viewport_handles = handles.clone();
        let browse_focus = self.app_editor.browse_focus.clone();
        let mut last_viewport = window.viewport_size();
        subscriptions.push(cx.observe_window_bounds(window, move |root, window, cx| {
            let viewport = window.viewport_size();
            if viewport == last_viewport {
                return;
            }
            last_viewport = viewport;
            if !window.is_window_active()
                || !root.app_editor.is_current_draft(draft_id)
                || !root.app_editor.owns_form_focus(window, cx)
            {
                return;
            }
            if browse_focus.is_focused(window) {
                if let Some(draft) = &root.app_editor.draft {
                    draft.scroll.scroll_to_item(2);
                }
            } else if let Some(index) = viewport_handles
                .iter()
                .position(|handle| handle.is_focused(window))
            {
                if let Some(draft) = &root.app_editor.draft {
                    draft.scroll.scroll_to_item(index);
                }
            }
            cx.notify();
        }));
        self.app_editor.draft = Some(AddAppDraft {
            mode,
            show_args: baseline.show_args,
            collapsed: false,
            baseline,
            label,
            description,
            path,
            args,
            scroll,
            _focus_subscriptions: subscriptions,
        });
        let (form_key, form_mount) = self.app_editor.attach_form_mount();
        self.floating_workspace.mount(form_key, form_mount);
        if focus {
            self.app_editor.focus_form_default(window, cx);
        }
        self.app_editor.status = None;
        cx.notify();
    }

    fn browse_app_path(
        &mut self,
        draft_id: EntityId,
        path_id: EntityId,
        form_key: floating_workspace::FloatingWindowKey,
        form_mount: floating_workspace::MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.app_editor.is_current_draft(draft_id) || self.restart_admission.is_fenced()
            || !self.app_editor.is_current_form_mount(form_key, form_mount)
            || !self.app_editor.draft.as_ref().is_some_and(|draft| draft.path.entity_id() == path_id)
            || !window.is_window_active()
            || window.has_active_dialog(cx) || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id()) { return; }
        let Ok(Some(native)) = checked_active_dialog_owner(window) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if self.native_window != Some(native) || current_foreground_identity() != Some(native.identity)
            || !json_utility::native_host_current(&self.root_visibility, revision, Some(native), false) { return; }
        self.app_editor.browse_focus.focus(window, cx);
        if !self.app_editor.browse_focus.is_focused(window) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(attempt) = self.app_editor.picker.begin() else { return; };
        let lease = Arc::new(AtomicBool::new(true));
        let blur_lease = lease.clone();
        self.app_editor.picker_guard = Some(cx.on_blur(&self.app_editor.browse_focus, window, move |_, _, _| {
            blur_lease.store(false, Ordering::Release);
        }));
        self.app_editor.picker_lease = Some(lease.clone());
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let visibility = self.root_visibility.clone(); let admission = self.restart_admission.clone();
        let task = cx.background_executor().spawn(async move {
            if !lease.load(Ordering::Acquire) || admission.is_fenced() || current_foreground_identity() != Some(native.identity)
                || !json_utility::native_host_current(&visibility, revision, Some(native), false) { return None; }
            picker.pick_file()
        });
        let root = cx.entity().downgrade(); let host = window.window_handle();
        cx.spawn(async move |_, cx| {
            let selected = task.await;
            let mut result = Some(selected);
            let updated = host.update(cx, |_, window, app| { let _ = root.update(app, |root, cx| {
                if !root.app_editor.picker.finish(attempt) { return; }
                root.app_editor.picker_lease = None; root.app_editor.picker_guard = None;
                #[cfg(windows)]
                if result.as_ref().is_some_and(Option::is_none) { root.pane_escape_latched = true; }
                let current_draft = root.app_editor.draft.as_ref().is_some_and(|draft| draft.label.entity_id() == draft_id && draft.path.entity_id() == path_id);
                let current_host = !root.restart_admission.is_fenced()
                    && root.root_window.is_some_and(|live| live.window_id() == host.window_id())
                    && root.native_window == Some(native) && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&root.root_visibility, revision, Some(native), false)
                    && !window.has_active_dialog(cx)
                    && root.app_editor.browse_focus.is_focused(window)
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx);
                if picker_may_apply(root.app_editor.open, current_draft, current_host, result.as_ref().is_some_and(Option::is_some))
                    && let Some(path) = result.take().flatten() {
                    if let Some(value) = selected_path_text(&path) {
                        if let Some(draft) = &root.app_editor.draft {
                            match &draft.path {
                                AppDraftField::Single(input) => input.update(cx, |input, cx| input.set_value(value.to_owned(), window, cx)),
                                AppDraftField::Multiline(input) => input.update(cx, |input, cx| input.set_value(value.to_owned(), window, cx)),
                            }
                            root.app_editor.status = None;
                        }
                    } else { root.app_editor.status = Some("The selected path cannot be represented in this editor.".into()); }
                }
                if root.restart_status.as_deref() == Some(APP_PICKER_STATUS) { root.restart_status = None; }
                cx.notify();
            }); });
            if updated.is_err() { let _ = root.update(cx, |root, cx| {
                if root.app_editor.picker.finish(attempt) {
                    root.app_editor.picker_lease = None; root.app_editor.picker_guard = None;
                    if root.restart_status.as_deref() == Some(APP_PICKER_STATUS) { root.restart_status = None; }
                    cx.notify();
                }
            }); }
            drop(permit);
        }).detach();
        cx.notify();
    }

    fn submit_add_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.app_editor.operation_pending()
            || (self.app_editor.catalog_stale
                && matches!(
                    self.app_editor.draft.as_ref().map(|draft| &draft.mode),
                    Some(DraftMode::Edit(_))
                ))
        {
            return;
        }
        let Some(snapshot) = self.app_editor.snapshot(cx) else {
            return;
        };
        let Some(mode) = self
            .app_editor
            .draft
            .as_ref()
            .map(|draft| draft.mode.clone())
        else {
            return;
        };
        let is_add = matches!(&mode, DraftMode::Add);
        self.run_app_write(
            is_add,
            move || match mode {
                DraftMode::Add => multi_launcher::actions::AddAction::new(
                    &snapshot.label,
                    &snapshot.description,
                    &snapshot.path,
                    snapshot.show_args,
                    &snapshot.args,
                )
                .map_err(|error| AppWriteError::Message(error.to_owned()))
                .and_then(|action| {
                    action.commit(ACTIONS_FILE).map_err(|error| {
                        AppWriteError::Message(format!("Could not save app: {error:#}"))
                    })
                }),
                DraftMode::Edit(target) => multi_launcher::actions::EditAction::new(
                    target,
                    &snapshot.label,
                    &snapshot.description,
                    &snapshot.path,
                    snapshot.show_args,
                    &snapshot.args,
                )
                .map_err(|error| AppWriteError::Message(error.to_owned()))
                .and_then(|action| action.commit(ACTIONS_FILE).map_err(checked_action_error)),
            },
            window,
            cx,
        );
    }

    fn remove_app(
        &mut self,
        selection: CatalogSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.app_editor.open
            || self.app_editor.operation_pending()
            || self.app_editor.draft.is_some()
        {
            return;
        }
        let Some(target) = self.app_editor.target(&selection) else {
            self.app_editor.status =
                Some("App selection is stale. Refresh and select it again.".into());
            cx.notify();
            return;
        };
        self.run_app_write(
            false,
            move || {
                multi_launcher::actions::RemoveAction::new(target)
                    .commit(ACTIONS_FILE)
                    .map_err(checked_action_error)
            },
            window,
            cx,
        );
    }

    fn run_app_write(
        &mut self,
        return_to_new: bool,
        write: impl FnOnce() -> Result<Vec<CatalogAction>, AppWriteError> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(operation) = self.restart_admission.admit() else {
            return;
        };
        let Some(receipt) = self.app_editor.begin_write() else {
            return;
        };
        let form_receipt = self.app_editor.current_form_mount();
        cx.notify();
        let task = cx.background_executor().spawn(async move {
            write().map(CatalogSnapshot::from_rows)
        });
        let root = cx.entity().downgrade();
        let window_handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = window_handle.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    let form_restore = result.is_ok()
                        && root.app_editor.open
                        && window.is_window_active()
                        && form_receipt.is_some_and(|(key, mount)| {
                            root.app_editor.is_current_form_mount(key, mount)
                                && root.app_editor.owns_form_focus(window, cx)
                        })
                        && !root.restart_admission.is_fenced();
                    let catalog_restore = result.is_ok()
                        && form_receipt.is_none()
                        && root
                            .app_editor
                            .floating_mount_identity()
                            .is_some_and(|mount| root.app_editor.is_current_mount(mount))
                        && window.is_window_active()
                        && root.app_editor.owns_floating_focus(window, cx)
                        && !root.restart_admission.is_fenced();
                    let failed = result.is_err();
                    let retire_form = !failed
                        && form_receipt.is_some_and(|(key, mount)| {
                            root.app_editor.is_current_form_mount(key, mount)
                        });
                    let verified_folders = result.as_ref().ok().map(|snapshot| snapshot.verified_folders.clone());
                    if root.app_editor.finish_write(receipt, result) {
                        if let Some(verified_folders) = verified_folders {
                            root.publish_app_editor_search_actions(verified_folders, window, cx);
                        }
                        if failed && root.app_editor.open {
                            if let Some(draft) = &root.app_editor.draft {
                                draft.scroll.scroll_to_item(5);
                            }
                        }
                        if retire_form {
                            if let Some(key) = root.app_editor.retire_form_mount() {
                                root.floating_workspace.retire(key);
                            }
                        }
                        clear_app_diagnostic(&mut root.restart_status);
                        if form_restore || catalog_restore {
                            root.floating_workspace.raise(FLOATING_KEY);
                            root.app_editor.focus_after_draft(return_to_new, window, cx);
                        }
                        cx.notify();
                    }
                });
            });
            drop(operation);
        })
        .detach();
    }

    fn cancel_add_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.app_editor.operation_pending() {
            return;
        }
        let restore_catalog = self.app_editor.owns_form_focus(window, cx)
            && !self.restart_admission.is_fenced();
        let Some(draft) = self.app_editor.draft.take() else {
            return;
        };
        if let Some(key) = self.app_editor.retire_form_mount() {
            self.floating_workspace.retire(key);
        }
        self.app_editor.status = if self.app_editor.catalog_stale {
            Some("App selection is stale. Refresh and select it again.".into())
        } else {
            None
        };
        clear_app_diagnostic(&mut self.restart_status);
        if restore_catalog {
            if self
                .app_editor
                .floating_mount_identity()
                .is_some_and(|mount| self.app_editor.is_current_mount(mount))
            {
                self.floating_workspace.raise(FLOATING_KEY);
            }
            self.app_editor.focus_after_draft(matches!(draft.mode, DraftMode::Add), window, cx);
        }
        cx.notify();
    }

    fn close_app_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.app_editor.open
            || self.app_editor.operation_pending()
            || self.app_editor.draft.is_some()
        {
            return;
        }
        let restore = self.app_editor.owns_floating_focus(window, cx)
            && !self.restart_admission.is_fenced();
        self.app_editor.open = false;
        self.app_editor.reads.invalidate();
        self.app_editor.draft = None;
        self.app_editor.retire_mount();
        self.floating_workspace.unmount(FLOATING_KEY);
        if !self.app_editor.catalog_stale {
            self.app_editor.status = None;
        }
        let origin = self.app_editor.return_focus.take();
        if restore {
            if let Some(origin) = origin.filter(|focus| self.focus_handle.contains(focus, window)) {
                origin.focus(window, cx);
            }
        }
        cx.notify();
    }

    fn close_app_editor_frame(
        &mut self,
        mount: floating_workspace::MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.app_editor.is_current_mount(mount) {
            self.close_app_editor(window, cx);
        }
    }

    fn close_app_editor_form_frame(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.app_editor.is_current_form_mount(key, mount) {
            self.cancel_add_app(window, cx);
        }
    }

    fn cancel_app_editor_form(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.app_editor.is_current_form_mount(key, mount) {
            self.cancel_add_app(window, cx);
        }
    }

    fn toggle_app_editor_collapsed(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match key {
            FLOATING_KEY if self.app_editor.is_current_mount(mount) => {
                self.floating_workspace.raise(key);
                self.app_editor.collapsed = !self.app_editor.collapsed;
                self.app_editor.focus_default(window, cx);
            }
            floating_workspace::FloatingWindowKey::AppEditorForm(_)
                if self.app_editor.is_current_form_mount(key, mount) =>
            {
                self.floating_workspace.raise(key);
                if let Some(draft) = self.app_editor.draft.as_mut() {
                    draft.collapsed = !draft.collapsed;
                }
                self.app_editor.focus_form_default(window, cx);
            }
            _ => return,
        }
        cx.notify();
    }

    pub(super) fn render_app_editor_frame(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<AnyElement> {
        let mount = self.app_editor.floating_mount_identity()?;
        if !self.app_editor.is_current_mount(mount) {
            return None;
        }
        self.floating_workspace.mount(FLOATING_KEY, mount);
        if !self.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx) {
            return None;
        }
        let available = self
            .root_body_viewport
            .unwrap_or_else(|| root_scroll_viewport_size(self.root_scroll.bounds()));
        let preferred = self.floating_workspace.preferred_size(FLOATING_KEY, FLOATING_DEFAULT_SIZE);
        let fitted = self.floating_workspace.fitted_rect(FLOATING_KEY, preferred, available)?;
        let title_capture = self.floating_workspace.reserve_capture(
            FLOATING_KEY,
            mount,
            floating_workspace::PointerKind::Move,
        )?;
        let resize_capture = self.floating_workspace.reserve_capture(
            FLOATING_KEY,
            mount,
            floating_workspace::PointerKind::Resize,
        )?;
        let panel = AppEditorPanel::new(
            cx.entity().downgrade(),
            &self.app_editor,
            mount,
            (fitted.fitted.width - 2.0 * metrics.panel_padding).max(1.0),
            (fitted.fitted.height - FLOATING_TITLE_HEIGHT - 2.0 * metrics.panel_padding).max(40.0),
            metrics,
            palette,
        );
        Some(floating_frame(
            panel.into_any_element(),
            FLOATING_KEY,
            mount,
            self.app_editor.collapsed,
            self.app_editor.operation_pending() || self.app_editor.draft.is_some(),
            self.app_editor.owner_focus.clone(),
            self.app_editor.resize_focus.clone(),
            Some(self.app_editor.body_scroll.clone()),
            "App Editor",
            fitted,
            title_capture,
            resize_capture,
            palette,
            metrics,
            window,
            cx,
        ))
    }

    pub(super) fn render_app_editor_form_frame(
        &mut self,
        window: &Window,
        cx: &mut Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<AnyElement> {
        let (key, mount) = self.app_editor.current_form_mount()?;
        if !self.app_editor.is_current_form_mount(key, mount) {
            return None;
        }
        self.floating_workspace.mount(key, mount);
        if !self.floating_workspace_mount_is_current(key, mount, cx) {
            return None;
        }
        let available = self
            .root_body_viewport
            .unwrap_or_else(|| root_scroll_viewport_size(self.root_scroll.bounds()));
        let preferred = self
            .floating_workspace
            .preferred_size(key, FORM_FLOATING_DEFAULT_SIZE);
        let fitted = self.floating_workspace.fitted_rect(key, preferred, available)?;
        let title_capture = self.floating_workspace.reserve_capture(
            key,
            mount,
            floating_workspace::PointerKind::Move,
        )?;
        let resize_capture = self.floating_workspace.reserve_capture(
            key,
            mount,
            floating_workspace::PointerKind::Resize,
        )?;
        let panel = AddAppFormPanel::new(
            cx.entity().downgrade(),
            &self.app_editor,
            key,
            mount,
            (fitted.fitted.width - 2.0 * metrics.panel_padding).max(1.0),
            (fitted.fitted.height - FLOATING_TITLE_HEIGHT - 2.0 * metrics.panel_padding)
                .max(40.0),
            metrics,
            palette,
        )?;
        let collapsed = self
            .app_editor
            .draft
            .as_ref()
            .is_some_and(|draft| draft.collapsed);
        let title = if self
            .app_editor
            .draft
            .as_ref()
            .is_some_and(|draft| matches!(&draft.mode, DraftMode::Edit(_)))
        {
            "Edit App"
        } else {
            "Add App"
        };
        Some(floating_frame(
            panel.into_any_element(),
            key,
            mount,
            collapsed,
            self.app_editor.operation_pending(),
            self.app_editor.form_focus.clone(),
            self.app_editor.form_resize_focus.clone(),
            None,
            title,
            fitted,
            title_capture,
            resize_capture,
            palette,
            metrics,
            window,
            cx,
        ))
    }

    pub(super) fn app_editor_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.app_editor.open {
            return false;
        }

        let form = self.app_editor.current_form_mount();
        if let Some((key, mount)) = form.filter(|_| {
            self.app_editor.owns_form_focus(window, cx)
                && quick_help_escape_capture_should_close(&window.context_stack(), true)
        }) {
            self.pane_escape_latched = true;
            self.cancel_app_editor_form(key, mount, window, cx);
            return true;
        }

        if self.app_editor.owns_floating_focus(window, cx)
            && quick_help_escape_capture_should_close(&window.context_stack(), true)
        {
            // The catalog remains open while its separate draft form is live.
            if self.app_editor.draft.is_some() {
                return true;
            }
            self.close_app_editor(window, cx);
            return true;
        }
        false
    }
}

#[derive(IntoElement)]
pub(super) struct AppEditorPanel {
    root: WeakEntity<RootWindow>,
    mount: floating_workspace::MountIdentity,
    width: f32,
    viewport_height: f32,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
    new_focus: FocusHandle,
    has_draft: bool,
    filter: Option<Entity<InputState>>,
    catalog: Arc<[CatalogAction]>,
    catalog_revision: u64,
    catalog_error: Option<String>,
    catalog_loading: bool,
    catalog_stale: bool,
    catalog_list: ListState,
    saved_group_focus: FocusHandle,
    indexed_actions: Arc<Vec<CatalogAction>>,
    indexed_generation: u64,
    indexed_matches: Arc<Vec<usize>>,
    status: Option<String>,
    pending: bool,
}

#[derive(IntoElement)]
struct AddAppFormPanel {
    root: WeakEntity<RootWindow>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    width: f32,
    viewport_height: f32,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
    arguments_focus: FocusHandle,
    browse_focus: FocusHandle,
    draft: AddAppPanelDraft,
    status: Option<String>,
    pending: bool,
    catalog_stale: bool,
}

struct AddAppPanelDraft {
    label: AppDraftField,
    description: AppDraftField,
    path: AppDraftField,
    args: AppDraftField,
    show_args: bool,
    editing: bool,
    scroll: ScrollHandle,
}

impl AppEditorPanel {
    pub(super) fn new(
        root: WeakEntity<RootWindow>,
        state: &AppEditorState,
        mount: floating_workspace::MountIdentity,
        width: f32,
        viewport_height: f32,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Self {
        Self {
            root,
            mount,
            width,
            viewport_height,
            metrics,
            palette,
            new_focus: state.new_focus.clone(),
            has_draft: state.draft.is_some(),
            status: state.draft.is_none().then(|| state.status.clone()).flatten(),
            filter: state.filter.clone(),
            catalog: state.catalog.clone(),
            catalog_revision: state.catalog_revision,
            catalog_error: state.catalog_error.clone(),
            catalog_loading: state.reads.pending.is_some(),
            catalog_stale: state.catalog_stale,
            catalog_list: state.catalog_list.clone(),
            saved_group_focus: state.saved_group_focus.clone(),
            indexed_actions: state.indexed_actions.clone(),
            indexed_generation: state.indexed_generation,
            indexed_matches: state.indexed_matches.clone(),
            pending: state.operation_pending(),
        }
    }
}

impl AddAppFormPanel {
    fn new(
        root: WeakEntity<RootWindow>,
        state: &AppEditorState,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        width: f32,
        viewport_height: f32,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<Self> {
        let draft = state.draft.as_ref()?;
        Some(Self {
            root,
            key,
            mount,
            width,
            viewport_height,
            metrics,
            palette,
            arguments_focus: state.arguments_focus.clone(),
            browse_focus: state.browse_focus.clone(),
            draft: AddAppPanelDraft {
                label: draft.label.clone(),
                description: draft.description.clone(),
                path: draft.path.clone(),
                args: draft.args.clone(),
                show_args: draft.show_args,
                editing: matches!(&draft.mode, DraftMode::Edit(_)),
                scroll: draft.scroll.clone(),
            },
            status: state.status.clone(),
            pending: state.operation_pending(),
            catalog_stale: state.catalog_stale,
        })
    }
}

fn render_saved_catalog_group(
    catalog: &[CatalogAction],
    filter: &str,
    revision: u64,
    mount: floating_workspace::MountIdentity,
    root: &WeakEntity<RootWindow>,
    focus: &FocusHandle,
    pending: bool,
    stale: bool,
    loading: bool,
    error: Option<&str>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
) -> AnyElement {
    let mut group = div().id("app-catalog-saved-group").track_focus(focus)
        .role(Role::Group).aria_label("Saved apps")
        .flex().flex_col().gap_y(px(metrics.item_spacing_y)).w_full().min_w(px(0.0)).min_h(px(1.0));
    if loading { group = group.child(Label::new("Loading apps…")); }
    if let Some(error) = error { group = group.child(Label::new(error.to_owned())); }
    for (index, row) in catalog.iter().enumerate().filter(|(_, row)| catalog_matches(row, filter)) {
        let selection = CatalogSelection { revision, index, original: row.clone() };
        let edit_selection = selection.clone();
        let edit_root = root.clone();
        let remove_root = root.clone();
        let edit_mount = mount;
        let remove_mount = mount;
        let mut item = div().id(("app-catalog-row", index)).flex().flex_col().w_full().min_w(px(0.0))
            .child(Label::new(row.label.clone()))
            .child(Label::new(row.desc.clone()))
            .child(Label::new(row.action.clone()));
        if let Some(args) = &row.args {
            item = item.child(Label::new("Arguments")).child(Label::new(args.clone()));
        }
        group = group.child(item.child(
            div().flex().flex_row().gap_x(px(metrics.item_spacing_x))
                .child(Button::new(("app-catalog-edit", index)).label("Edit")
                    .disabled(pending || stale)
                    .on_click(move |_, window, app| {
                        let selection = edit_selection.clone();
                        let _ = edit_root.update(app, |root, cx| {
                            if root.app_editor.is_current_mount(edit_mount) {
                                root.edit_app(selection, window, cx);
                            }
                        });
                    }))
                .child(Button::new(("app-catalog-remove", index)).label("Remove")
                    .disabled(pending || stale)
                    .on_click(move |_, window, app| {
                        let selection = selection.clone();
                        let _ = remove_root.update(app, |root, cx| {
                            if root.app_editor.is_current_mount(remove_mount) {
                                root.remove_app(selection, window, cx);
                            }
                        });
                    })),
        ));
    }
    group.into_any_element()
}

fn render_indexed_catalog_row(
    action: &CatalogAction,
    generation: u64,
    ordinal: usize,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
) -> AnyElement {
    let id = format!("app-indexed-row-{generation}-{ordinal}");
    let mut row = div().id(id).flex().flex_col().w_full().min_w(px(0.0))
        .pb(px(metrics.item_spacing_y))
        .child(Label::new(format!("Label: {}", action.label)).w_full().min_w(px(0.0)).whitespace_normal())
        .child(Label::new(format!("Description: {}", action.desc)).w_full().min_w(px(0.0)).whitespace_normal())
        .child(Label::new(format!("Path: {}", action.action)).w_full().min_w(px(0.0)).whitespace_normal());
    if let Some(args) = &action.args {
        row = row.child(Label::new(format!("Args: {args}")).w_full().min_w(px(0.0)).whitespace_normal());
    }
    row.into_any_element()
}

impl RenderOnce for AppEditorPanel {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        let metrics = self.metrics;
        let mount = self.mount;
        let mut panel = div()
            .id("app-editor-catalog")
            .flex()
            .flex_col()
            .gap_y(px(metrics.item_spacing_y))
            .w(px(self.width))
            .max_w_full()
            .text_color(appearance::to_hsla(self.palette.primary_text))
            .text_size(px(metrics.body_text_size))
            .line_height(px(metrics.line_height));

        let new_root = self.root.clone();
        let close_root = self.root.clone();
        let refresh_root = self.root.clone();
        let filter_text = self
            .filter
            .as_ref()
            .map(|filter| catalog_filter(filter.read(app).value().as_str()))
            .unwrap_or_default();
        let catalog = self.catalog.clone();
        let indexed_actions = self.indexed_actions.clone();
        let indexed_matches = self.indexed_matches.clone();
        let indexed_generation = self.indexed_generation;
        let revision = self.catalog_revision;
        let row_root = self.root.clone();
        let saved_group_focus = self.saved_group_focus.clone();
        let pending = self.pending;
        let has_draft = self.has_draft;
        let stale = self.catalog_stale;
        let loading = self.catalog_loading;
        let catalog_error = self.catalog_error.clone();
        let catalog_list = list(self.catalog_list.clone(), move |slot, _, _| {
            if slot == 0 {
                return render_saved_catalog_group(
                    &catalog,
                    &filter_text,
                    revision,
                    mount,
                    &row_root,
                    &saved_group_focus,
                    pending || has_draft,
                    stale,
                    loading,
                    catalog_error.as_deref(),
                    metrics,
                );
            }
            let Some(&ordinal) = indexed_matches.get(slot - 1) else {
                return div().into_any_element();
            };
            let Some(action) = indexed_actions.get(ordinal) else {
                return div().into_any_element();
            };
            render_indexed_catalog_row(action, indexed_generation, ordinal, metrics)
        });
        let viewport_height = if self.viewport_height > 0.0 {
            self.viewport_height
        } else {
            window.viewport_size().height.as_f32()
        };
        let reserved_height = 2.0 * metrics.panel_padding
            + metrics.heading_text_size.max(metrics.line_height)
            + 4.0 * metrics.row_min_height
            + 7.0 * metrics.item_spacing_y
            + if self.status.is_some() {
                metrics.line_height + metrics.item_spacing_y
            } else {
                0.0
            };
        let body_height = (viewport_height - reserved_height).max(40.0);
        panel = panel
            .children(
                self.filter
                    .as_ref()
                    .map(|filter| Input::new(filter).aria_label("Filter apps")),
            )
            .child(
                div()
                    .id("app-catalog-list")
                    .w_full()
                    .h(px(body_height))
                    .flex_shrink_0()
                    .on_scroll(|_, _, cx| cx.stop_propagation())
                    .child(catalog_list.size_full()),
            )
            .children(self.status.map(Label::new))
            .child(
                Button::new("app-editor-refresh")
                    .label("Refresh")
                    .disabled(self.pending || self.has_draft)
                    .on_click(move |_, window, app| {
                        let _ = refresh_root.update(app, |root, cx| {
                            if root.app_editor.is_current_mount(mount) {
                                root.refresh_app_catalog(window, cx);
                            }
                        });
                    }),
            )
            .child(
                Button::new("app-editor-new")
                    .label("New App")
                    .disabled(self.pending || self.has_draft)
                    .track_focus(&self.new_focus)
                    .on_click(move |_, window, app| {
                        let _ = new_root.update(app, |root, cx| {
                            if root.app_editor.is_current_mount(mount) {
                                root.new_app_draft(window, cx);
                            }
                        });
                    }),
            )
            .child(
                Button::new("app-editor-close")
                    .label("Close")
                    .disabled(self.pending || self.has_draft)
                    .on_click(move |_, window, app| {
                        let _ = close_root.update(app, |root, cx| {
                            if root.app_editor.is_current_mount(mount) {
                                root.close_app_editor(window, cx);
                            }
                        });
                    }),
            );
        panel
    }
}

impl RenderOnce for AddAppFormPanel {
    fn render(self, _window: &mut Window, _app: &mut App) -> impl IntoElement {
        let metrics = self.metrics;
        let mount = self.mount;
        let key = self.key;
        let draft = self.draft;
        let draft_id = draft.label.entity_id();
        let checkbox_root = self.root.clone();
        let args_state = draft.args.clone();
        let arguments_focus = self.arguments_focus.clone();
        let checkbox = Checkbox::new("add-app-arguments")
            .checked(draft.show_args)
            .disabled(self.pending)
            .track_focus(&self.arguments_focus)
            .accessibility_label("Add arguments")
            .on_change(move |state, _, window, app| {
                let _ = checkbox_root.update(app, |root, cx| {
                    if !root.app_editor.is_current_form_mount(key, mount)
                        || !root.app_editor.is_current_draft(draft_id)
                    {
                        return;
                    }
                    if let Some(draft) = root.app_editor.draft.as_mut() {
                        let enabled = state == CheckboxState::Checked;
                        if !enabled && args_state.focus_handle(cx).is_focused(window) {
                            arguments_focus.focus(window, cx);
                        }
                        draft.show_args = enabled;
                        cx.notify();
                    }
                });
            })
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_x(px(metrics.item_spacing_x))
                    .child(
                        CheckboxIndicator::new()
                            .checked(draft.show_args)
                            .size(px(18.0))
                            .rounded(px(3.0))
                            .border_1()
                            .border_color(appearance::to_hsla(self.palette.control_border))
                            .when(draft.show_args, |indicator| {
                                indicator.bg(appearance::to_hsla(self.palette.accent))
                            })
                            .items_center()
                            .justify_center()
                            .child(if draft.show_args { "✓" } else { "" }),
                    )
                    .child(Label::new("Add arguments")),
            );
        let cancel_root = self.root.clone();
        let submit_root = self.root.clone();
        let browse_root = self.root.clone();
        let path_id = draft.path.entity_id();
        let tab_root = self.root.clone();
        let mut panel = div()
            .id("app-editor-add-edit-form")
            .key_context("AppEditorForm")
            .flex()
            .flex_col()
            .gap_y(px(metrics.item_spacing_y))
            .w(px(self.width))
            .max_w_full()
            .text_color(appearance::to_hsla(self.palette.primary_text))
            .text_size(px(metrics.body_text_size))
            .line_height(px(metrics.line_height))
            .capture_key_down(move |event: &KeyDownEvent, window, app| {
                if event.keystroke.key != "tab" || !window.is_window_active() {
                    return;
                }
                let _ = tab_root.update(app, |root, cx| {
                    if root.app_editor.is_current_form_mount(key, mount)
                        && root.app_editor.is_current_draft(draft_id)
                        && root.app_editor.form_focus.contains_focused(window, cx)
                    {
                        cx.notify();
                    }
                });
            });

        let reserved_height = 2.0 * metrics.panel_padding
            + metrics.row_min_height
            + 2.0 * metrics.button_padding_y
            + 4.0 * metrics.item_spacing_y;
        let body_height = (self.viewport_height - reserved_height).max(40.0);
        let body = div()
            .id("add-app-body")
            .flex()
            .flex_col()
            .gap_y(px(metrics.item_spacing_y))
            .max_h(px(body_height))
            .flex_shrink_0()
            .overflow_y_scroll()
            .track_scroll(&draft.scroll)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .child(Label::new("Label"))
                    .child(draft.label.render("Label", self.pending)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .child(Label::new("Description"))
                    .child(draft.description.render("Description", self.pending)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .child(Label::new("Path"))
                    .child(draft.path.render("Path", self.pending))
                    .child(
                        Button::new("add-app-browse")
                            .label("Browse…")
                            .track_focus(&self.browse_focus)
                            .disabled(self.pending)
                            .on_click(move |_, window, app| {
                                let _ = browse_root.update(app, |root, cx| {
                                    if root.app_editor.is_current_form_mount(key, mount) {
                                        root.browse_app_path(
                                            draft_id,
                                            path_id,
                                            key,
                                            mount,
                                            window,
                                            cx,
                                        );
                                    }
                                });
                            }),
                    ),
            )
            .child(div().flex_shrink_0().child(checkbox))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_shrink_0()
                    .when(draft.show_args, |row| {
                        row.child(Label::new("Args"))
                            .child(draft.args.render("Args", self.pending))
                    }),
            )
            .children(self.status.map(Label::new));
        panel = panel
            .child(body)
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_x(px(metrics.item_spacing_x))
                    .child(
                        Button::new("add-app-submit")
                            .label(if draft.editing { "Save" } else { "Add" })
                            .disabled(
                                self.pending || (draft.editing && self.catalog_stale),
                            )
                            .on_click(move |_, window, app| {
                                let _ = submit_root.update(app, |root, cx| {
                                    if root.app_editor.is_current_form_mount(key, mount)
                                        && root.app_editor.is_current_draft(draft_id)
                                    {
                                        root.submit_add_app(window, cx);
                                    }
                                });
                            }),
                    )
                    .child(
                        Button::new("add-app-cancel")
                            .label("Cancel")
                            .disabled(self.pending)
                            .on_click(move |_, window, app| {
                                let _ = cancel_root.update(app, |root, cx| {
                                    root.cancel_app_editor_form(key, mount, window, cx);
                                });
                            }),
                    ),
            );
        panel
    }
}

fn floating_frame(
    panel: AnyElement,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    collapsed: bool,
    close_blocked: bool,
    owner_focus: FocusHandle,
    resize_focus: FocusHandle,
    body_scroll: Option<ScrollHandle>,
    title: &'static str,
    rect: floating_workspace::FittedFloatingRect,
    title_capture: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    window: &Window,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let rect = app_editor_frame_rect(rect, collapsed);
    let root = cx.entity().downgrade();
    let id_suffix = match key {
        FLOATING_KEY => "catalog".to_owned(),
        floating_workspace::FloatingWindowKey::AppEditorForm(id) => {
            format!("form-{}-{}", id.0, id.1)
        }
        _ => "stale".to_owned(),
    };
    let title_id = format!("app-editor-floating-titlebar-{id_suffix}");
    let drag_id = format!("app-editor-floating-drag-region-{id_suffix}");
    let close_id = format!("app-editor-window-close-{id_suffix}");
    let collapse_id = format!("app-editor-collapse-{id_suffix}");
    let resize_id = format!("app-editor-floating-resize-handle-{id_suffix}");
    let content_id = format!("app-editor-floating-content-{id_suffix}");
    let body_id = format!("app-editor-floating-body-scroll-{id_suffix}");
    let frame_id = format!("app-editor-floating-frame-{id_suffix}");
    let aria = format!("{title} floating window");
    let title_payload = super::FloatingWorkspacePointerPayload {
        capture: title_capture,
        resize: None,
        geometry: rect,
    };
    let title_mouse_down = title_payload.clone();
    let title_drag = title_payload;
    let resize_payload = super::FloatingWorkspacePointerPayload {
        capture: resize_capture,
        resize: None,
        geometry: rect,
    };
    let resize_mouse_down = resize_payload.clone();
    let resize_drag = resize_payload;
    let close_root = root.clone();
    let collapse_root = root.clone();
    let title_bar = div()
        .id(SharedString::from(title_id))
        .role(Role::Group)
        .aria_label(format!("{title} title bar"))
        .flex()
        .flex_shrink_0()
        .items_center()
        .w_full()
        .h(px(FLOATING_TITLE_HEIGHT))
        .px(px(metrics.panel_padding))
        .gap_2()
        .bg(appearance::to_hsla(palette.panel_surface))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(
            div()
                .id(SharedString::from(drag_id))
                .role(Role::Group)
                .aria_label(format!("{title} title bar drag region"))
                .flex()
                .flex_1()
                .h_full()
                .items_center()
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
                .child(Label::new(title).text_size(px(metrics.heading_text_size))),
        )
        .child(
            Button::new(SharedString::from(collapse_id))
                .label(if collapsed { "▢" } else { "—" })
                .on_click(move |_, window, app| {
                    let _ = collapse_root.update(app, |root, cx| {
                        root.toggle_app_editor_collapsed(key, mount, window, cx);
                    });
                }),
        )
        .child(
            Button::new(SharedString::from(close_id))
                .label("Close")
                .disabled(close_blocked)
                .on_click(move |_, window, app| {
                    let _ = close_root.update(app, |root, cx| match key {
                        FLOATING_KEY => root.close_app_editor_frame(mount, window, cx),
                        floating_workspace::FloatingWindowKey::AppEditorForm(_) => {
                            root.close_app_editor_form_frame(key, mount, window, cx)
                        }
                        _ => {}
                    });
                }),
        );
    let resize_handle = div()
        .id(SharedString::from(resize_id))
        .absolute()
        .right_0()
        .bottom_0()
        .size(px(26.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title} window"))
        .key_context("AppEditor")
        .track_focus(&resize_focus)
        .tab_index(0)
        .bg(appearance::to_hsla(palette.panel_surface))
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
    let focused = owner_focus.contains_focused(window, cx) || resize_focus.is_focused(window);
    let mut body_content = div()
        .id(SharedString::from(body_id))
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .p(px(metrics.panel_padding))
        .child(panel);
    if let Some(scroll) = body_scroll.as_ref() {
        body_content = body_content
            .overflow_y_scroll()
            .track_scroll(scroll);
    } else {
        body_content = body_content.overflow_hidden();
    }
    let body = div()
        .id(SharedString::from(content_id))
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .overflow_hidden()
        .child(body_content)
        .child(resize_handle);
    let body = if collapsed {
        div().into_any_element()
    } else {
        body.into_any_element()
    };
    floating_workspace::floating_frame(
        SharedString::from(frame_id),
        aria,
        rect,
        appearance::to_hsla(palette.panel_surface),
        appearance::to_hsla(if focused {
            palette.focus
        } else {
            palette.control_border
        }),
        metrics.corner_radius,
        title_bar,
        body,
    )
    .track_focus(&owner_focus)
    .key_context("AppEditor")
    .occlude()
    .on_drop(cx.listener(move |root, paths: &ExternalPaths, window, cx| {
        if root.floating_workspace_mount_is_current(key, mount, cx) {
            root.receive_external_drop(paths.0.iter().cloned().collect(), window, cx)
        }
    }))
    .capture_any_mouse_down(cx.listener(move |root, _, _, cx| {
        if root.floating_workspace_mount_is_current(key, mount, cx) {
            root.capture_root_pointer_down(cx);
        }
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

#[cfg(test)]
mod tests {
    use super::{
        AddAppWrites, CatalogAction, CatalogReads, CatalogSelection, catalog_filter,
        catalog_matches, app_editor_frame_rect, app_editor_mount_matches,
        floating_mount_identity,
    };

    #[test]
    fn add_app_write_accepts_only_live_receipt_once() {
        let mut writes = AddAppWrites::default();
        let first = writes.begin().unwrap();
        assert!(writes.begin().is_none());
        assert!(!writes.finish(first.wrapping_add(1)));
        assert_eq!(writes.pending, Some(first));
        assert!(writes.finish(first));
        assert!(!writes.finish(first));
        let second = writes.begin().unwrap();
        assert_ne!(first, second);
        assert!(!writes.finish(first));
        assert_eq!(writes.pending, Some(second));
        assert!(writes.finish(second));
    }

    #[test]
    fn catalog_filter_matches_egui_literal_rules() {
        let row = CatalogAction {
            label: "My App".into(),
            desc: "A Description".into(),
            action: "C:/Tools/Run.exe".into(),
            args: Some("secret args".into()),
        };
        let matches = |filter| catalog_matches(&row, &catalog_filter(filter));
        assert!(matches("  "));
        assert!(matches("APP"));
        assert!(matches("description"));
        assert!(matches("TOOLS"));
        assert!(!matches(" app "));
        assert!(!matches("secret"));
    }

    #[test]
    fn browse_path_preserves_unicode_and_rejects_unrepresentable_values() {
        use std::path::Path;
        assert_eq!(super::selected_path_text(Path::new("C:\\音楽\\café.exe")), Some("C:\\音楽\\café.exe"));
        assert_eq!(super::selected_path_text(Path::new("bad\npath")), None);
        #[cfg(windows)] {
            use std::os::windows::ffi::OsStringExt;
            let invalid = std::ffi::OsString::from_wide(&[0xd800]);
            assert_eq!(super::selected_path_text(Path::new(&invalid)), None);
        }
    }

    #[test]
    fn browse_receipt_rejects_cancel_stale_draft_and_hidden_host() {
        assert!(super::picker_may_apply(true, true, true, true));
        assert!(!super::picker_may_apply(true, true, true, false));
        assert!(!super::picker_may_apply(true, false, true, true));
        assert!(!super::picker_may_apply(true, true, false, true));
        assert!(!super::picker_may_apply(false, true, true, true));
        let mut receipts = super::AddAppWrites::default();
        let attempt = receipts.begin().unwrap();
        assert!(receipts.begin().is_none());
        assert!(receipts.finish(attempt));
        assert!(!receipts.finish(attempt));
    }

    #[test]
    fn catalog_saved_remeasurement_and_index_splice_preserve_scroll_anchor() {
        let list = gpui_kit::ListState::new(1, gpui_kit::ListAlignment::Top, gpui_kit::px(800.0));
        let anchor = gpui_kit::ListOffset { item_ix: 0, offset_in_item: gpui_kit::px(35.0) };
        list.scroll_to(anchor);
        list.remeasure_items(0..1);
        list.splice(1..1, 10);
        assert_eq!(list.logical_scroll_top(), anchor);
        assert_eq!(list.item_count(), 11);
    }

    #[test]
    fn indexed_filter_preserves_original_ordinals_and_excludes_args() {
        let rows = vec![
            CatalogAction { label: "Notes".into(), desc: "first".into(), action: "C:/one.md".into(), args: Some("secret".into()) },
            CatalogAction { label: "Notes".into(), desc: "second".into(), action: "C:/two.txt".into(), args: None },
            CatalogAction { label: "Other".into(), desc: "notes".into(), action: "C:/three.txt".into(), args: None },
        ];
        assert_eq!(super::indexed_match_ordinals(&rows, &catalog_filter("  ")), [0, 1, 2]);
        assert_eq!(super::indexed_match_ordinals(&rows, &catalog_filter("NOTES")), [0, 1, 2]);
        assert_eq!(super::indexed_match_ordinals(&rows, &catalog_filter("TWO.TXT")), [1]);
        assert!(super::indexed_match_ordinals(&rows, &catalog_filter(" notes ")).is_empty());
        assert!(super::indexed_match_ordinals(&rows, &catalog_filter("secret")).is_empty());
    }

    #[test]
    fn selection_requires_published_revision_and_preserves_duplicate_identity() {
        let row = CatalogAction {
            label: "same".into(),
            desc: "desc".into(),
            action: "path".into(),
            args: Some(" exact ".into()),
        };
        let rows = vec![row.clone(), row.clone()];
        let selection = CatalogSelection {
            revision: 7,
            index: 1,
            original: row,
        };
        assert!(selection.target(&rows, 8, false).is_none());
        assert!(selection.target(&rows, 7, true).is_none());
        let target = selection.target(&rows, 7, false).unwrap();
        let mut changed = rows.clone();
        changed.remove(0);
        assert!(
            multi_launcher::actions::RemoveAction::new(target.clone())
                .apply_to(&mut changed)
                .is_err()
        );
        let mut unchanged = rows;
        multi_launcher::actions::RemoveAction::new(target)
            .apply_to(&mut unchanged)
            .unwrap();
        assert_eq!(unchanged.len(), 1);
    }

    #[test]
    fn catalog_reads_reject_superseded_and_retired_receipts() {
        let mut reads = CatalogReads::default();
        let first = reads.begin();
        let second = reads.begin();
        assert!(!reads.finish(first));
        assert!(reads.finish(second));
        assert!(!reads.finish(second));
        let before_close_or_commit = reads.begin();
        reads.invalidate();
        let reopened = reads.begin();
        assert!(!reads.finish(before_close_or_commit));
        assert!(reads.finish(reopened));
    }

    #[test]
    fn app_editor_mount_rejects_closed_and_reopened_receipts() {
        let owner = super::utility_mount::MountOwner::default();
        let first = owner.attach();
        let first_identity = floating_mount_identity(&first);
        assert!(app_editor_mount_matches(Some(&first), first_identity));

        let reopened = owner.attach();
        let reopened_identity = floating_mount_identity(&reopened);
        assert!(!app_editor_mount_matches(Some(&reopened), first_identity));
        assert!(app_editor_mount_matches(Some(&reopened), reopened_identity));

        owner.retire();
        assert!(!app_editor_mount_matches(Some(&reopened), reopened_identity));
        assert!(!app_editor_mount_matches(None, reopened_identity));
    }

    #[test]
    fn app_editor_float_reopen_keeps_geometry_and_raises_current_mount() {
        let owner = super::utility_mount::MountOwner::default();
        let mut workspace = super::floating_workspace::FloatingWorkspace::default();
        let first = owner.attach();
        let first_identity = floating_mount_identity(&first);
        workspace.mount(super::FLOATING_KEY, first_identity);
        let preferred = super::PreferredWindowSize {
            width: 760.0,
            height: 540.0,
        };
        assert!(workspace.set_preferred_size(super::FLOATING_KEY, preferred));
        let stale_capture = workspace
            .reserve_capture(
                super::FLOATING_KEY,
                first_identity,
                super::floating_workspace::PointerKind::Move,
            )
            .unwrap();
        let geometry = workspace
            .fitted_rect(
                super::FLOATING_KEY,
                preferred,
                super::AppliedWindowSize {
                    width: 1200.0,
                    height: 900.0,
                },
            )
            .unwrap();
        assert!(workspace.begin_capture(stale_capture, 10.0, 10.0, geometry));

        let note_key = super::floating_workspace::FloatingWindowKey::NoteEditor(
            super::floating_workspace::NoteEditorWindowId(1),
        );
        workspace.mount(note_key, super::floating_workspace::MountIdentity {
            generation: 1,
            session_epoch: 2,
        });
        assert!(workspace.raise(super::FLOATING_KEY));
        assert_eq!(workspace.focused_window(), Some(super::FLOATING_KEY));

        workspace.unmount(super::FLOATING_KEY);
        let reopened = owner.attach();
        let reopened_identity = floating_mount_identity(&reopened);
        workspace.mount(super::FLOATING_KEY, reopened_identity);
        assert!(!workspace.is_mounted(super::FLOATING_KEY, first_identity));
        assert!(!workspace.begin_capture(stale_capture, 10.0, 10.0, geometry));
        assert!(!workspace.finish_capture(stale_capture));
        assert_eq!(workspace.focused_window(), Some(super::FLOATING_KEY));
        assert_eq!(workspace.preferred_size(super::FLOATING_KEY, super::FLOATING_DEFAULT_SIZE), preferred);
    }

    #[test]
    fn app_editor_form_mount_is_distinct_and_retirement_preserves_catalog() {
        let catalog_owner = super::utility_mount::MountOwner::default();
        let form_owner = super::utility_mount::MountOwner::default();
        let mut workspace = super::floating_workspace::FloatingWorkspace::default();

        let catalog_receipt = catalog_owner.attach();
        let catalog_mount = floating_mount_identity(&catalog_receipt);
        workspace.mount(super::FLOATING_KEY, catalog_mount);
        let catalog_size = super::PreferredWindowSize {
            width: 810.0,
            height: 590.0,
        };
        assert!(workspace.set_preferred_size(super::FLOATING_KEY, catalog_size));

        let first_form_receipt = form_owner.attach();
        let first_form_key = super::form_window_key(&first_form_receipt);
        let first_form_mount = floating_mount_identity(&first_form_receipt);
        assert_ne!(first_form_key, super::FLOATING_KEY);
        workspace.mount(first_form_key, first_form_mount);
        assert!(workspace.set_preferred_size(
            first_form_key,
            super::PreferredWindowSize {
                width: 700.0,
                height: 500.0,
            },
        ));
        let stale_drag = workspace
            .reserve_capture(
                first_form_key,
                first_form_mount,
                super::floating_workspace::PointerKind::Move,
            )
            .unwrap();

        form_owner.retire();
        let replacement_receipt = form_owner.attach();
        let replacement_key = super::form_window_key(&replacement_receipt);
        let replacement_mount = floating_mount_identity(&replacement_receipt);
        assert_ne!(replacement_key, first_form_key);
        workspace.retire(first_form_key);
        workspace.mount(replacement_key, replacement_mount);

        assert!(!workspace.capture_is_current(stale_drag));
        assert!(workspace.is_mounted(super::FLOATING_KEY, catalog_mount));
        assert!(workspace.is_mounted(replacement_key, replacement_mount));
        assert_eq!(
            workspace.preferred_size(super::FLOATING_KEY, catalog_size),
            catalog_size
        );
        assert_eq!(
            workspace.preferred_size(
                replacement_key,
                super::FORM_FLOATING_DEFAULT_SIZE,
            ),
            super::FORM_FLOATING_DEFAULT_SIZE
        );
        assert_eq!(
            workspace.mounted_order(),
            [super::FLOATING_KEY, replacement_key]
        );
    }

    #[test]
    fn app_editor_collapse_preserves_requested_geometry() {
        let rect = super::floating_workspace::FittedFloatingRect {
            requested: super::floating_workspace::FloatingRect {
                x: 12.0,
                y: 24.0,
                width: 820.0,
                height: 600.0,
            },
            fitted: super::floating_workspace::FloatingRect {
                x: 12.0,
                y: 24.0,
                width: 820.0,
                height: 600.0,
            },
        };
        let collapsed = app_editor_frame_rect(rect, true);
        assert_eq!(collapsed.fitted.height, super::FLOATING_TITLE_HEIGHT);
        assert_eq!(collapsed.requested.height, rect.requested.height);
        let expanded = app_editor_frame_rect(collapsed, false);
        assert_eq!(expanded.fitted.height, rect.fitted.height);
    }
}
