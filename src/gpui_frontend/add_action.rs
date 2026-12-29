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
const FOLDER_REPAIR_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 380.0,
    height: 420.0,
};
const FOLDER_REPAIR_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.0,
    height: 300.0,
};
pub(super) const FLOATING_TITLE_HEIGHT: f32 = 36.0;
static NEXT_REPAIR_PRESENTATION_TOKEN: std::sync::atomic::AtomicU64 =
    std::sync::atomic::AtomicU64::new(1);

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
    available: AppliedWindowSize,
) -> floating_workspace::FittedFloatingRect {
    if collapsed {
        return rect.fit_title_only(FLOATING_TITLE_HEIGHT, available);
    }
    rect.fitted = floating_workspace::fit_rect(rect.requested, available);
    rect
}

#[derive(Clone)]
pub(super) struct CatalogSnapshot {
    pub(super) rows: Vec<CatalogAction>,
    verified_folders: Vec<CatalogAction>,
    pub(super) actions_version: u64,
}

impl CatalogSnapshot {
    pub(super) fn from_rows(rows: Vec<CatalogAction>) -> Self {
        Self::at_version(rows, multi_launcher::actions::actions_version())
    }

    fn at_version(rows: Vec<CatalogAction>, actions_version: u64) -> Self {
        let verified_folders = super::saved_folder::verified_actions(&rows);
        Self {
            rows,
            verified_folders,
            actions_version,
        }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AppEditorMenuAction {
    Open,
    Close,
    Keep,
}

fn app_editor_menu_action(open: bool, operation_pending: bool, has_draft: bool) -> AppEditorMenuAction {
    if operation_pending || has_draft {
        AppEditorMenuAction::Keep
    } else if open {
        AppEditorMenuAction::Close
    } else {
        AppEditorMenuAction::Open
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
    catalog_actions_version: u64,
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
    actions_version: u64,
    index: usize,
    original: CatalogAction,
}

impl CatalogSelection {
    fn target(
        &self,
        catalog: &[CatalogAction],
        revision: u64,
        actions_version: u64,
        stale: bool,
    ) -> Option<multi_launcher::actions::CustomActionRowTarget> {
        if stale
            || revision != self.revision
            || actions_version != self.actions_version
            || catalog.get(self.index) != Some(&self.original)
        {
            return None;
        }
        multi_launcher::actions::custom_action_row_target(catalog, self.index)
    }
}

#[derive(Clone)]
enum DraftMode {
    Add,
    Edit(multi_launcher::actions::CustomActionRowTarget),
    Repair {
        selected: multi_launcher::target_repair::SelectedTarget,
        replacement_kind: multi_launcher::target_repair::FilesystemTargetKind,
        token: u64,
    },
}

impl DraftMode {
    fn stale_after_catalog_change(&self, rows: &[CatalogAction], version: u64) -> bool {
        match self {
            Self::Add => false,
            Self::Edit(target) => !target.is_current(rows),
            Self::Repair {
                selected: multi_launcher::target_repair::SelectedTarget::Action {
                    actions_version, index, original, ..
                }, ..
            } => *actions_version != version || rows.get(*index) != Some(original),
            Self::Repair { .. } => false,
        }
    }
}

fn repair_draft_matches(
    mode: &DraftMode,
    selected: &multi_launcher::target_repair::SelectedTarget,
    replacement_kind: multi_launcher::target_repair::FilesystemTargetKind,
    token: u64,
) -> bool {
    matches!(
        mode,
        DraftMode::Repair {
            selected: current,
            replacement_kind: current_kind,
            token: current_token,
        } if current.same_capture(selected)
            && *current_kind == replacement_kind
            && *current_token == token
    )
}

#[derive(Clone)]
struct UsageRepairKeys {
    old_key: String,
    old_count: Option<u32>,
    new_key: String,
    new_count: Option<u32>,
}

fn apply_usage_repair_keys(
    usage: &mut std::collections::HashMap<String, u32>,
    keys: UsageRepairKeys,
) {
    for (key, count) in [(keys.old_key, keys.old_count), (keys.new_key, keys.new_count)] {
        if let Some(count) = count {
            usage.insert(key, count);
        } else {
            usage.remove(&key);
        }
    }
}

#[derive(Clone)]
struct AppRepairSuccess {
    publication: RepairPublication,
    usage_keys: Result<Option<UsageRepairKeys>, String>,
}

#[derive(Clone)]
enum RepairPublication {
    AppCatalog(Result<(u64, CatalogSnapshot), String>),
    Folders,
}

#[derive(Clone)]
struct AppRepairReceipt {
    write: u64,
    form_key: floating_workspace::FloatingWindowKey,
    form_mount: floating_workspace::MountIdentity,
    draft_id: EntityId,
    selected: multi_launcher::target_repair::SelectedTarget,
    replacement_kind: multi_launcher::target_repair::FilesystemTargetKind,
    token: u64,
    root_window_id: WindowId,
    native: NativeWindow,
    visibility: RootVisibility,
    visibility_revision: u64,
    usage_gate: u64,
}

fn repair_catalog_snapshot(
    root: &std::path::Path,
    commit: &multi_launcher::target_repair::RepairCommit,
) -> Result<(u64, CatalogSnapshot), String> {
    if let (Some(rows), Some(version)) = (&commit.custom_actions, commit.actions_version)
        && multi_launcher::actions::actions_version() == version
    {
        return Ok((
            version,
            CatalogSnapshot::at_version(rows.clone(), version),
        ));
    }
    load_canonical_app_catalog(root)
}

pub(super) fn load_canonical_app_catalog(
    root: &std::path::Path,
) -> Result<(u64, CatalogSnapshot), String> {
    let (version, loaded) = multi_launcher::actions::read_actions_snapshot(root.join(ACTIONS_FILE))
        .map_err(|error| format!("Could not refresh repaired app catalog: {error}"))?;
    let rows = match loaded {
        multi_launcher::common::persistence::LoadState::Missing
        | multi_launcher::common::persistence::LoadState::Empty => Vec::new(),
        multi_launcher::common::persistence::LoadState::Loaded(rows) => rows,
    };
    Ok((version, CatalogSnapshot::at_version(rows, version)))
}

fn repair_usage_keys(
    root: &std::path::Path,
    rekey: Option<&(String, String)>,
) -> Result<Option<UsageRepairKeys>, String> {
    let Some((old_key, new_key)) = rekey else {
        return Ok(None);
    };
    let path = root.join(multi_launcher::usage::USAGE_FILE);
    let entries = match multi_launcher::usage::load_usage_typed(&path)
        .map_err(|error| format!("Could not refresh target usage ranking: {error}"))?
    {
        multi_launcher::common::persistence::LoadState::Missing
        | multi_launcher::common::persistence::LoadState::Empty => Vec::new(),
        multi_launcher::common::persistence::LoadState::Loaded(entries) => entries,
    };
    let count_for = |key: &str| {
        entries
            .iter()
            .rev()
            .find(|entry| entry.action == key)
            .map(|entry| entry.count)
    };
    Ok(Some(UsageRepairKeys {
        old_key: old_key.clone(),
        old_count: count_for(old_key),
        new_key: new_key.clone(),
        new_count: count_for(new_key),
    }))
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

#[derive(Clone)]
struct RepairPickerReceipt {
    selected: multi_launcher::target_repair::SelectedTarget,
    replacement_kind: multi_launcher::target_repair::FilesystemTargetKind,
    token: u64,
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
    pub(super) fn has_folder_repair_draft(&self) -> bool {
        self.open && matches!(self.draft.as_ref().map(|draft| &draft.mode),
            Some(DraftMode::Repair { selected, .. }) if selected.is_folder_entry())
    }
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
            catalog_actions_version: 0,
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

    pub(super) fn form_sizes(&self) -> (PreferredWindowSize, PreferredWindowSize) {
        if matches!(self.draft.as_ref().map(|draft| &draft.mode),
            Some(DraftMode::Repair { selected, .. }) if selected.is_folder_entry())
        {
            (FOLDER_REPAIR_MIN_SIZE, FOLDER_REPAIR_DEFAULT_SIZE)
        } else {
            (FORM_FLOATING_MIN_SIZE, FORM_FLOATING_DEFAULT_SIZE)
        }
    }

    fn is_current_repair_form(
        &self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        draft_id: EntityId,
        selected: &multi_launcher::target_repair::SelectedTarget,
        replacement_kind: multi_launcher::target_repair::FilesystemTargetKind,
        token: u64,
    ) -> bool {
        self.is_current_form_mount(key, mount)
            && self.draft.as_ref().is_some_and(|draft| {
                draft.label.entity_id() == draft_id
                    && repair_draft_matches(
                        &draft.mode,
                        selected,
                        replacement_kind,
                        token,
                    )
            })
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
            match &draft.mode {
                DraftMode::Repair { .. } => draft.path.focus_handle(cx).focus(window, cx),
                _ => draft.label.focus_handle(cx).focus(window, cx),
            }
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

    pub(super) fn adopt_watched_actions(&mut self, rows: &[CatalogAction], version: u64) {
        if !self.open {
            return;
        }
        self.reads.invalidate();
        let stale = self.draft.as_ref().is_some_and(|draft| {
            draft.mode.stale_after_catalog_change(rows, version)
        });
        self.publish_catalog_at_version(rows.to_vec(), version);
        if stale {
            self.catalog_stale = true;
            self.status = Some("App selection is stale. Cancel or refresh and select it again.".into());
        }
    }

    fn publish_catalog_at_version(&mut self, rows: Vec<CatalogAction>, actions_version: u64) {
        if self.catalog_stale {
            self.status = None;
        }
        self.catalog_revision = self.catalog_revision.wrapping_add(1).max(1);
        self.catalog_actions_version = actions_version;
        self.catalog = rows.into();
        self.catalog_list.remeasure_items(0..1);
        self.catalog_stale = false;
        self.catalog_error = None;
    }

    fn target(
        &self,
        selection: &CatalogSelection,
    ) -> Option<multi_launcher::actions::CustomActionRowTarget> {
        selection.target(
            &self.catalog,
            self.catalog_revision,
            self.catalog_actions_version,
            self.catalog_stale,
        )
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
        self.begin_operation("Saving app changes...")
    }

    fn begin_repair(&mut self) -> Option<u64> {
        self.begin_operation("Repairing saved target...")
    }

    fn begin_operation(&mut self, status: &'static str) -> Option<u64> {
        let receipt = self.writes.begin()?;
        self.reads.invalidate();
        self.status = Some(status.to_owned());
        Some(receipt)
    }

    fn finish_repair_operation(&mut self, receipt: u64) -> bool {
        self.writes.finish(receipt)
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
                self.publish_catalog_at_version(snapshot.rows, snapshot.actions_version);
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
    /// Open a saved result only after the durable catalog still matches the issued row.
    pub(super) fn start_context_app_action(
        &mut self,
        receipt: ContextFavoriteReceipt,
        target: context_authoring::SavedTarget,
        repair: bool,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.app_editor.accepts_external_drop()
            || self.app_editor.sheet_lease.is_some()
            || !focus.is_focused(window)
            || !self.context_favorite_is_live(&receipt, window, cx)
            || !self.external_owner_is_current(Some(&focus), window, cx)
            || context_authoring::saved_target(&receipt.result, &self.search_catalog.canonical_saved,
                self.search_catalog.canonical_revision, multi_launcher::actions::actions_version()).as_ref() != Some(&target)
        { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let blur_guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let inactive = lease.clone();
        let active_guard = cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() { inactive.store(false, Ordering::Release); }
        });
        self.app_editor.sheet_lease = Some(lease.clone());
        let app_data_root = self.app_data_root.path().to_path_buf();
        let task = cx.background_executor().spawn(async move { load_canonical_app_catalog(&app_data_root) });
        let root = cx.entity().downgrade();
        let host = window.window_handle();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let _guards = (blur_guard, active_guard);
            let result = task.await;
            let fallback = root.clone();
            let fallback_lease = lease.clone();
            let delivered = host.update(cx, |_, window, cx| {
                let _ = root.update(cx, |root, cx| {
                    if !root.app_editor.sheet_lease.as_ref().is_some_and(|current| Arc::ptr_eq(current, &lease)) { return; }
                    root.app_editor.sheet_lease = None;
                    root.resume_saved_actions_watch();
                    let valid = lease.load(Ordering::Acquire)
                        && root.context_favorite_serial == receipt.serial
                        && root.context_favorite_is_live(&receipt, window, cx)
                        && focus.is_focused(window) && !window.has_active_dialog(cx)
                        && root.external_owner_is_current(Some(&focus), window, cx)
                        && root.app_editor.accepts_external_drop()
                        && context_authoring::saved_target(&receipt.result, &root.search_catalog.canonical_saved,
                            root.search_catalog.canonical_revision, multi_launcher::actions::actions_version()).as_ref() == Some(&target);
                    if !valid { cx.notify(); return; }
                    match result {
                        Ok((version, snapshot)) if context_authoring::snapshot_matches_target(
                            &target, &root.search_catalog.canonical_saved, &snapshot.rows, version,
                        ) => {
                            root.install_saved_app_action(snapshot, target.index, target.action, target.row,
                                repair, focus, window, cx);
                        }
                        Ok(_) => root.launcher_search_error = Some("App catalog changed; refresh before trying again.".into()),
                        Err(error) => root.launcher_search_error = Some(format!("Could not read app catalog: {error}")),
                    }
                    cx.notify();
                });
            });
            if delivered.is_err() {
                let _ = fallback.update(cx, |root, cx| {
                    if root.app_editor.sheet_lease.as_ref().is_some_and(|current| Arc::ptr_eq(current, &fallback_lease)) {
                        root.app_editor.sheet_lease = None;
                        root.resume_saved_actions_watch();
                        cx.notify();
                    }
                });
            }
        }).detach();
    }

    pub(super) fn install_saved_app_action(
        &mut self,
        snapshot: CatalogSnapshot,
        index: usize,
        action: Action,
        target: multi_launcher::actions::CustomActionRowTarget,
        repair: bool,
        focus: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.app_editor.accepts_external_drop()
            || snapshot.actions_version != multi_launcher::actions::actions_version()
            || snapshot.rows.get(index) != Some(&action)
            || snapshot.rows.iter().filter(|candidate| *candidate == &action).count() != 1
            || multi_launcher::actions::custom_action_row_target(&snapshot.rows, index).as_ref()
                != Some(&target)
        {
            return;
        }
        self.open_app_editor_with_focus(Some(focus), false, false, window, cx);
        if !self.app_editor.open { return; }
        self.app_editor.reads.invalidate();
        self.app_editor
            .publish_catalog_at_version(snapshot.rows, snapshot.actions_version);
        let selection = CatalogSelection {
            revision: self.app_editor.catalog_revision,
            actions_version: self.app_editor.catalog_actions_version,
            index,
            original: action,
        };
        if repair { self.repair_app_target(selection, window, cx); }
        else { self.edit_app(selection, window, cx); }
        self.publish_app_editor_search_actions(snapshot.verified_folders, window, cx);
    }
    pub(super) fn toggle_app_editor_from_menu(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() {
            return;
        }
        let previous = self.root_menu_previous_focus.clone()
            .filter(|focus| self.focus_handle.contains(focus, window));
        match app_editor_menu_action(
            self.app_editor.open,
            self.app_editor.operation_pending(),
            self.app_editor.draft.is_some(),
        ) {
            AppEditorMenuAction::Keep => return,
            AppEditorMenuAction::Open => {
                let origin = previous.unwrap_or_else(|| self.query.focus_handle(cx));
                self.open_app_editor(Some(origin), window, cx);
            }
            AppEditorMenuAction::Close => {
                // Menu focus temporarily masks the editor's usual close-time focus check.
                // Never restore a control from the catalog that is about to unmount.
                let destination = previous.into_iter().chain(self.app_editor.return_focus.clone())
                    .find(|focus| self.focus_handle.contains(focus, window)
                        && !self.app_editor.owner_focus.contains(focus, window)
                        && focus != &self.app_editor.resize_focus)
                    .unwrap_or_else(|| self.query.focus_handle(cx));
                self.close_app_editor(window, cx);
                destination.focus(window, cx);
            }
        }
        if self.file_menu_open {
            self.root_menu_action_routed_focus = true;
        }
    }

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
            self.seed_attached_utility_size(FLOATING_KEY, cx);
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
        let app_data_root = self.app_data_root.path().to_path_buf();
        let task = cx.background_executor().spawn(async move {
            load_canonical_app_catalog(&app_data_root)
        });
        let root = cx.entity().downgrade();
        let window_handle = window.window_handle();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = window_handle.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    if root.app_editor.open && root.app_editor.reads.finish(receipt) {
                        match result {
                            Ok((version, snapshot))
                                if multi_launcher::actions::actions_version() == version =>
                            {
                                root.app_editor.publish_catalog_at_version(snapshot.rows.clone(), version);
                                root.publish_app_editor_search_actions(snapshot.verified_folders, window, cx);
                            }
                            Ok(_) => {
                                root.app_editor.catalog_stale = true;
                                root.app_editor.status = Some("Actions changed while refreshing. Refresh the saved catalog again.".into());
                                root.refresh_app_catalog(window, cx);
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

    fn refresh_app_catalog_without_window(&mut self, cx: &mut Context<Self>) {
        if !self.app_editor.open || self.app_editor.operation_pending() {
            return;
        }
        let receipt = self.app_editor.reads.begin();
        let root_path = self.app_data_root.path().to_path_buf();
        let task = cx.background_executor().spawn(async move {
            load_canonical_app_catalog(&root_path)
        });
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let _ = root.update(cx, |root, cx| {
                if !root.app_editor.open || !root.app_editor.reads.finish(receipt) {
                    return;
                }
                match result {
                    Ok((version, snapshot))
                        if multi_launcher::actions::actions_version() == version =>
                    {
                        root.app_editor
                            .publish_catalog_at_version(snapshot.rows.clone(), version);
                        root.publish_saved_search_actions(
                            snapshot.rows,
                            snapshot.verified_folders,
                            cx,
                        );
                    }
                    Ok(_) => {
                        root.app_editor.catalog_stale = true;
                        root.app_editor.status = Some(
                            "Actions changed while refreshing. Refresh the saved catalog again.".into(),
                        );
                        root.refresh_app_catalog_without_window(cx);
                    }
                    Err(error) => root.app_editor.catalog_error = Some(error),
                }
                cx.notify();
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

    fn repair_app_target(
        &mut self,
        selection: CatalogSelection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.app_editor.open
            || self.app_editor.operation_pending()
            || self.app_editor.draft.is_some()
            || self.app_editor.catalog_stale
        {
            return;
        }
        if self.app_editor.target(&selection).is_none() {
            self.app_editor.status =
                Some("App selection is stale. Refresh and select it again.".into());
            cx.notify();
            return;
        }
        if selection.actions_version != multi_launcher::actions::actions_version() {
            self.app_editor.catalog_stale = true;
            self.app_editor.status =
                Some("Actions changed. Refresh before repairing this target.".into());
            self.refresh_app_catalog(window, cx);
            return;
        }
        let selected = multi_launcher::target_repair::SelectedTarget::Action {
            original: selection.original.clone(),
            index: selection.index,
            actions_version: selection.actions_version,
            allowed_kind: multi_launcher::target_repair::ActionTargetKind::FileOrFolder,
        };
        let token = NEXT_REPAIR_PRESENTATION_TOKEN
            .fetch_add(1, Ordering::Relaxed)
            .max(1);
        self.open_app_draft(
            DraftMode::Repair {
                selected,
                replacement_kind: multi_launcher::target_repair::FilesystemTargetKind::File,
                token,
            },
            Some(selection.original),
            window,
            cx,
        );
    }

    pub(super) fn open_folder_repair(
        &mut self,
        action: &CatalogAction,
        origin: FocusHandle,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.app_editor.accepts_external_drop()
            || self.folder_authoring.busy()
            || self.bookmark_authoring.busy()
            || self.external_drop.busy()
            || self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "folders")
            || self.restart_admission.is_fenced()
            || !self.external_owner_is_current(Some(&origin), window, cx)
        {
            return;
        }
        let selected = match multi_launcher::plugins::folders::repair_target_for_result(action) {
            Ok(selected) => selected,
            Err(message) => {
                self.launcher_search_error = Some(message.into());
                cx.notify();
                return;
            }
        };
        if !self.app_editor.open {
            self.app_editor.open = true;
            self.app_editor.return_focus = Some(origin);
        }
        self.open_app_draft(
            DraftMode::Repair {
                selected,
                replacement_kind: multi_launcher::target_repair::FilesystemTargetKind::Folder,
                token: NEXT_REPAIR_PRESENTATION_TOKEN.fetch_add(1, Ordering::Relaxed).max(1),
            },
            None,
            window,
            cx,
        );
    }

    fn finish_standalone_repair(
        &mut self,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        self.app_editor.open = false;
        let origin = self.app_editor.return_focus.take();
        if let (Some(window), Some(origin)) = (window, origin)
            && self.focus_handle.contains(&origin, window)
        {
            origin.focus(window, cx);
        }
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
        let repairing = matches!(&mode, DraftMode::Repair { .. });
        let baseline = original
            .map(|row| AddAppSnapshot {
                label: row.label,
                description: row.desc,
                path: if repairing { String::new() } else { row.action },
                show_args: !repairing && row.args.is_some(),
                args: if repairing { String::new() } else { row.args.unwrap_or_default() },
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
        let path = AppDraftField::new(if repairing { "" } else { &baseline.path }, window, cx);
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
        self.seed_attached_utility_size(form_key, cx);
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
        self.browse_form_path(
            draft_id,
            path_id,
            form_key,
            form_mount,
            None,
            window,
            cx,
        );
    }

    fn browse_repair_path(
        &mut self,
        draft_id: EntityId,
        path_id: EntityId,
        form_key: floating_workspace::FloatingWindowKey,
        form_mount: floating_workspace::MountIdentity,
        selected: multi_launcher::target_repair::SelectedTarget,
        replacement_kind: multi_launcher::target_repair::FilesystemTargetKind,
        token: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.browse_form_path(
            draft_id,
            path_id,
            form_key,
            form_mount,
            Some(RepairPickerReceipt {
                selected,
                replacement_kind,
                token,
            }),
            window,
            cx,
        );
    }

    fn browse_form_path(
        &mut self,
        draft_id: EntityId,
        path_id: EntityId,
        form_key: floating_workspace::FloatingWindowKey,
        form_mount: floating_workspace::MountIdentity,
        repair: Option<RepairPickerReceipt>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft_mode_matches = self.app_editor.draft.as_ref().is_some_and(|draft| {
            match (&draft.mode, repair.as_ref()) {
                (DraftMode::Repair { .. }, Some(repair)) => repair_draft_matches(
                    &draft.mode,
                    &repair.selected,
                    repair.replacement_kind,
                    repair.token,
                ),
                (DraftMode::Repair { .. }, None) | (_, Some(_)) => false,
                (_, None) => true,
            }
        });
        if !self.app_editor.is_current_draft(draft_id) || self.restart_admission.is_fenced()
            || !self.app_editor.is_current_form_mount(form_key, form_mount)
            || !self.app_editor.draft.as_ref().is_some_and(|draft| draft.path.entity_id() == path_id)
            || !draft_mode_matches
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
        let picker_kind = repair
            .as_ref()
            .map(|repair| repair.replacement_kind)
            .unwrap_or(multi_launcher::target_repair::FilesystemTargetKind::File);
        let visibility = self.root_visibility.clone(); let admission = self.restart_admission.clone();
        let task = cx.background_executor().spawn(async move {
            if !lease.load(Ordering::Acquire) || admission.is_fenced() || current_foreground_identity() != Some(native.identity)
                || !json_utility::native_host_current(&visibility, revision, Some(native), false) { return None; }
            match picker_kind {
                multi_launcher::target_repair::FilesystemTargetKind::File => picker.pick_file(),
                multi_launcher::target_repair::FilesystemTargetKind::Folder => picker.pick_folder(),
            }
        });
        let root = cx.entity().downgrade(); let host = window.window_handle();
        let repair_receipt = repair;
        cx.spawn(async move |_, cx| {
            let selected = task.await;
            let mut result = Some(selected);
            let updated = host.update(cx, |_, window, app| { let _ = root.update(app, |root, cx| {
                if !root.app_editor.picker.finish(attempt) { return; }
                root.resume_saved_actions_watch();
                root.app_editor.picker_lease = None; root.app_editor.picker_guard = None;
                #[cfg(windows)]
                if result.as_ref().is_some_and(Option::is_none) { root.pane_escape_latched = true; }
                let current_draft = root.app_editor.draft.as_ref().is_some_and(|draft| {
                    draft.label.entity_id() == draft_id
                        && draft.path.entity_id() == path_id
                        && match (&draft.mode, repair_receipt.as_ref()) {
                            (DraftMode::Repair { .. }, Some(repair)) => repair_draft_matches(
                                &draft.mode,
                                &repair.selected,
                                repair.replacement_kind,
                                repair.token,
                            ),
                            (DraftMode::Repair { .. }, None) | (_, Some(_)) => false,
                            (_, None) => true,
                        }
                });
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
                    root.resume_saved_actions_watch();
                    root.app_editor.picker_lease = None; root.app_editor.picker_guard = None;
                    if root.restart_status.as_deref() == Some(APP_PICKER_STATUS) { root.restart_status = None; }
                    cx.notify();
                }
            }); }
            drop(permit);
        }).detach();
        cx.notify();
    }

    fn set_repair_kind(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        draft_id: EntityId,
        selected: multi_launcher::target_repair::SelectedTarget,
        replacement_kind: multi_launcher::target_repair::FilesystemTargetKind,
        token: u64,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.app_editor.operation_pending()
            || self.restart_admission.is_fenced()
            || !self.app_editor.owns_form_focus(window, cx)
            || !self.app_editor.is_current_repair_form(
                key,
                mount,
                draft_id,
                &selected,
                match self.app_editor.draft.as_ref().map(|draft| &draft.mode) {
                    Some(DraftMode::Repair {
                        replacement_kind, ..
                    }) => *replacement_kind,
                    _ => return,
                },
                token,
            )
        {
            return;
        }
        if let Some(draft) = self.app_editor.draft.as_mut()
            && let DraftMode::Repair {
                selected: current,
                replacement_kind: current_kind,
                token: current_token,
            } = &mut draft.mode
            && current.same_capture(&selected)
            && *current_token == token
        {
            *current_kind = replacement_kind;
            self.app_editor.status = None;
            cx.notify();
        }
    }

    fn submit_add_app(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.app_editor.operation_pending()
            || (self.app_editor.catalog_stale
                && matches!(
                    self.app_editor.draft.as_ref().map(|draft| &draft.mode),
                    Some(DraftMode::Edit(_) | DraftMode::Repair { .. })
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
        if matches!(&mode, DraftMode::Repair { .. }) {
            return;
        }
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
                DraftMode::Repair { .. } => Err(AppWriteError::Message(
                    "Target repair must use its checked repair transaction.".into(),
                )),
            },
            window,
            cx,
        );
    }

    fn submit_repair_target(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        draft_id: EntityId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.app_editor.operation_pending()
            || self.restart_admission.is_fenced()
            || !self.app_editor.is_current_form_mount(key, mount)
            || !self.app_editor.owns_form_focus(window, cx)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        if self.folder_authoring.busy()
            || self.bookmark_authoring.busy()
            || self.external_drop.busy()
        {
            self.app_editor.status = Some(
                "Wait for the current Folder, Bookmark, or Explorer drop operation to finish before repairing a target."
                    .into(),
            );
            cx.notify();
            return;
        }
        let Some(root_window) = self.root_window else {
            return;
        };
        if root_window.window_id() != window.window_handle().window_id() {
            return;
        }
        let Some(native) = self.native_window else {
            return;
        };
        let visibility_revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if current_foreground_identity() != Some(native.identity)
            || !json_utility::native_host_current(
                &self.root_visibility,
                visibility_revision,
                Some(native),
                false,
            )
        {
            return;
        }
        let Some(draft) = self.app_editor.draft.as_ref() else {
            return;
        };
        if draft.label.entity_id() != draft_id {
            return;
        }
        let DraftMode::Repair {
            selected,
            replacement_kind,
            token,
        } = &draft.mode
        else {
            return;
        };
        let selected = selected.clone();
        if selected.is_folder_entry()
            && self.plugin_membership_pending == Some(multi_launcher::settings::PluginMembershipTarget::Folders)
        {
            return;
        }
        if self.app_editor.catalog_stale && !selected.is_folder_entry() {
            return;
        }
        let replacement_kind = *replacement_kind;
        let token = *token;
        let replacement = std::path::PathBuf::from(draft.path.value(cx));
        if !self.app_editor.is_current_repair_form(
            key,
            mount,
            draft_id,
            &selected,
            replacement_kind,
            token,
        ) {
            return;
        }
        let Some(operation) = self.restart_admission.admit() else {
            return;
        };
        let Some(write) = self.app_editor.begin_repair() else {
            return;
        };
        let Some(usage_gate) = self.external_launch.begin_usage_repair() else {
            self.app_editor.finish_repair_operation(write);
            self.resume_saved_actions_watch();
            self.app_editor.status = Some(
                "Wait for the current launcher action to finish before repairing this target."
                    .into(),
            );
            cx.notify();
            drop(operation);
            return;
        };
        let receipt = AppRepairReceipt {
            write,
            form_key: key,
            form_mount: mount,
            draft_id,
            selected: selected.clone(),
            replacement_kind,
            token,
            root_window_id: root_window.window_id(),
            native,
            visibility: self.root_visibility.clone(),
            visibility_revision,
            usage_gate,
        };
        let app_data_root = self.app_data_root.clone();
        let task = cx.background_executor().spawn(async move {
            let request = multi_launcher::target_repair::RepairRequest::new(
                selected,
                replacement,
            )
            .with_expected_replacement_kind(replacement_kind)
            .with_presentation_token(token);
            let radial = multi_launcher::radial::store::RadialStore::new(&app_data_root)
                .map_err(|_| multi_launcher::target_repair::RepairFailure {
                    kind: multi_launcher::target_repair::RepairFailureKind::OwnerUnavailable,
                    message: "Radial references could not be verified; no repair was written.",
                })?;
            // Load the exact rooted snapshot for every attempt. This keeps a
            // corrected external Radial file visible without making GPUI
            // startup depend on an optional Repair-only owner.
            let _ = radial.reload();
            let coordinator = multi_launcher::target_repair::TargetRepairCoordinator::new(
                app_data_root.path().to_path_buf(),
                Arc::new(radial),
                multi_launcher::hotfolder::HotFolderRulesStore::new(&app_data_root),
            );
            let commit = coordinator.repair(request)?;
            let publication = if commit.updated_folder.is_some() {
                RepairPublication::Folders
            } else {
                RepairPublication::AppCatalog(repair_catalog_snapshot(app_data_root.path(), &commit))
            };
            let usage_keys = repair_usage_keys(app_data_root.path(), commit.usage_rekey.as_ref());
            Ok::<_, multi_launcher::target_repair::RepairFailure>(AppRepairSuccess {
                publication,
                usage_keys,
            })
        });
        let root = cx.entity().downgrade();
        let window_handle = window.window_handle();
        cx.notify();
        cx.spawn(async move |_, cx| {
            let result = task.await;
            let result_for_fallback = result.clone();
            let settled = window_handle.update(cx, |_, window, app| {
                let _ = root.update(app, |root, cx| {
                    root.settle_repair_target(receipt.clone(), result, Some(window), cx);
                });
            });
            if settled.is_err() {
                let _ = root.update(cx, |root, cx| {
                    root.settle_repair_target(receipt, result_for_fallback, None, cx);
                });
            }
            drop(operation);
        })
        .detach();
    }

    fn settle_repair_target(
        &mut self,
        receipt: AppRepairReceipt,
        result: Result<AppRepairSuccess, multi_launcher::target_repair::RepairFailure>,
        mut window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) {
        let operation_current = self.app_editor.finish_repair_operation(receipt.write);
        self.resume_saved_actions_watch();
        let form_current = self.app_editor.is_current_repair_form(
            receipt.form_key,
            receipt.form_mount,
            receipt.draft_id,
            &receipt.selected,
            receipt.replacement_kind,
            receipt.token,
        );
        let focus_restore = operation_current
            && form_current
            && window.as_deref_mut().is_some_and(|window| {
                window.is_window_active()
                    && !window.has_active_dialog(cx)
                    && self.app_editor.owns_form_focus(window, cx)
                    && self.root_window.is_some_and(|root| {
                        root.window_id() == receipt.root_window_id
                    })
                    && self.native_window == Some(receipt.native)
                    && current_foreground_identity() == Some(receipt.native.identity)
                    && json_utility::native_host_current(
                        &receipt.visibility,
                        receipt.visibility_revision,
                        Some(receipt.native),
                        false,
                    )
            });

        match result {
            Err(error) => {
                if operation_current && form_current {
                    self.app_editor.status = Some(error.message.to_owned());
                    if self.restart_status.as_deref() == Some(APP_WRITE_RESTART_STATUS) {
                        self.restart_status = None;
                    }
                }
            }
            Ok(success) => {
                let AppRepairSuccess { publication, usage_keys } = success;
                let usage_warning = match usage_keys {
                    Ok(Some(keys)) => {
                        apply_usage_repair_keys(&mut self.search_catalog.usage, keys);
                        None
                    }
                    Ok(None) => None,
                    Err(error) => Some(format!(
                        "Target repaired, but its ranking could not be refreshed: {error}"
                    )),
                };

                let mut refresh_catalog = false;
                let mut publication_warning = usage_warning;
                match publication {
                    RepairPublication::AppCatalog(Ok((version, snapshot)))
                        if multi_launcher::actions::actions_version() == version =>
                    {
                        self.app_editor.reads.invalidate();
                        self.app_editor
                            .publish_catalog_at_version(snapshot.rows.clone(), version);
                        self.publish_saved_search_actions(
                            snapshot.rows,
                            snapshot.verified_folders,
                            cx,
                        );
                    }
                    RepairPublication::Folders => self.folder_updated(false, cx),
                    RepairPublication::AppCatalog(Ok(_)) => {
                        refresh_catalog = true;
                        publication_warning.get_or_insert_with(|| {
                            "Target repaired. Actions changed during refresh; reloading the saved catalog.".to_owned()
                        });
                    }
                    RepairPublication::AppCatalog(Err(error)) => {
                        refresh_catalog = true;
                        publication_warning.get_or_insert_with(|| {
                            format!("Target repaired, but the saved catalog could not be refreshed: {error}")
                        });
                    }
                }

                if operation_current && form_current {
                    if let Some(key) = self.app_editor.retire_form_mount() {
                        self.floating_workspace.retire(key);
                    }
                    self.app_editor.draft = None;
                    self.app_editor.status = publication_warning;
                    if self.restart_status.as_deref() == Some(APP_WRITE_RESTART_STATUS) {
                        self.restart_status = None;
                    }
                    if self.app_editor.floating_mount_identity().is_none() {
                        self.launcher_search_error = self.app_editor.status.take();
                        self.finish_standalone_repair(window.as_deref_mut().filter(|_| focus_restore), cx);
                    } else if focus_restore
                        && let Some(window) = window.as_deref_mut()
                    {
                        if self
                            .app_editor
                            .floating_mount_identity()
                            .is_some_and(|mount| self.app_editor.is_current_mount(mount))
                        {
                            self.floating_workspace.raise(FLOATING_KEY);
                        }
                        self.app_editor.focus_after_draft(false, window, cx);
                    }
                }

                if refresh_catalog && self.app_editor.open {
                    self.app_editor.catalog_stale = true;
                    if let Some(window) = window.as_deref_mut() {
                        self.refresh_app_catalog(window, cx);
                    } else {
                        self.refresh_app_catalog_without_window(cx);
                    }
                }

                // Keep an exact owner-version check at publication even when
                // the worker had a valid commit snapshot.
                if !operation_current && self.app_editor.open {
                    self.app_editor.status.get_or_insert_with(|| {
                        "Target repair completed; refresh the saved catalog.".to_owned()
                    });
                }
            }
        }
        self.external_launch
            .finish_usage_repair(receipt.usage_gate);
        cx.notify();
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
                        root.resume_saved_actions_watch();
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
        if self.app_editor.floating_mount_identity().is_none() {
            self.finish_standalone_repair(restore_catalog.then_some(window), cx);
            cx.notify();
            return;
        }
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

    pub(super) fn app_editor_attached_frames(
        &self,
        cx: &Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> (Option<AppEditorAttachedFrame>, Option<AppEditorAttachedFrame>) {
        let attached = |key, mount| AppEditorAttachedFrame {
            root: cx.weak_entity(),
            key,
            mount,
            palette,
            metrics,
        };
        let catalog = self.app_editor.floating_mount_identity()
            .map(|mount| attached(FLOATING_KEY, mount));
        let form = self.app_editor.current_form_mount()
            .map(|(key, mount)| attached(key, mount));
        (catalog, form)
    }

    #[inline(never)]
    fn render_app_editor_frame(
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
            available,
            title_capture,
            resize_capture,
            palette,
            metrics,
            window,
            cx,
        ))
    }

    #[inline(never)]
    fn render_app_editor_form_frame(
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
            .preferred_size(key, self.app_editor.form_sizes().1);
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
        let title = match self.app_editor.draft.as_ref().map(|draft| &draft.mode) {
            Some(DraftMode::Edit(_)) => "Edit App",
            Some(DraftMode::Repair { .. }) => "Repair Target",
            _ => "Add App",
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
            available,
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
    catalog_actions_version: u64,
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
    repair: Option<RepairPanelDraft>,
    scroll: ScrollHandle,
}

#[derive(Clone)]
struct RepairPanelDraft {
    selected: multi_launcher::target_repair::SelectedTarget,
    replacement_kind: multi_launcher::target_repair::FilesystemTargetKind,
    token: u64,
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
            catalog_actions_version: state.catalog_actions_version,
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
                repair: match &draft.mode {
                    DraftMode::Repair {
                        selected,
                        replacement_kind,
                        token,
                    } => Some(RepairPanelDraft {
                        selected: selected.clone(),
                        replacement_kind: *replacement_kind,
                        token: *token,
                    }),
                    _ => None,
                },
                scroll: draft.scroll.clone(),
            },
            status: state.status.clone(),
            pending: state.operation_pending(),
            catalog_stale: state.catalog_stale,
        })
    }
}

#[inline(never)]
fn render_repair_form(panel: &AddAppFormPanel, repair: &RepairPanelDraft) -> AnyElement {
    let metrics = panel.metrics;
    let mut frame = div()
        .id("app-editor-repair-form")
        .key_context("AppEditorForm")
        .flex()
        .flex_col()
        .gap_y(px(metrics.item_spacing_y))
        .w(px(panel.width))
        .h(px(panel.viewport_height))
        .max_w_full()
        .text_color(appearance::to_hsla(panel.palette.primary_text))
        .text_size(px(metrics.body_text_size))
        .line_height(px(metrics.line_height))
        .child(render_repair_body(panel, repair));
    if panel.pending {
        frame = frame.child(Label::new("Repair in progress"));
    }
    frame.child(render_repair_footer(panel, repair)).into_any_element()
}

#[inline(never)]
fn render_repair_body(panel: &AddAppFormPanel, repair: &RepairPanelDraft) -> AnyElement {
    let metrics = panel.metrics;
    let (label, description, metadata) = match &repair.selected {
        multi_launcher::target_repair::SelectedTarget::Action { original, .. } => (
            original.label.clone(),
            (!original.desc.is_empty()).then(|| original.desc.clone()),
            original
                .args
                .as_ref()
                .map(|args| ("Arguments".to_owned(), args.clone())),
        ),
        multi_launcher::target_repair::SelectedTarget::Folder { original, .. } => (
            original.label.clone(),
            None,
            original
                .alias
                .as_ref()
                .map(|alias| ("Alias".to_owned(), alias.clone())),
        ),
    };
    let old_path = repair.selected.original_path().to_owned();

    let mut body = div()
        .id("app-repair-body")
        .flex()
        .flex_col()
        .gap_y(px(metrics.item_spacing_y))
        .flex_1()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .track_scroll(&panel.draft.scroll)
        .child(Label::new("Saved target").text_size(px(metrics.heading_text_size)))
        .child(Label::new(label).w_full().min_w(px(0.0)).whitespace_normal());
    if let Some(description) = description {
        body = body.child(Label::new(description).w_full().min_w(px(0.0)).whitespace_normal());
    }
    if let Some((name, value)) = metadata {
        if repair.selected.is_folder_entry() {
            body = body.child(Label::new(format!("{name}  {value}")).w_full().min_w(px(0.0)).whitespace_normal());
        } else {
            body = body
                .child(Label::new(name))
                .child(Label::new(value).w_full().min_w(px(0.0)).whitespace_normal());
        }
    }
    body = body
        .child(Label::new(old_path).w_full().min_w(px(0.0)).whitespace_normal())
        .child(Label::new(
            "Choose an existing replacement. Repair updates the saved target and its supported references; it never launches it.",
        ).w_full().min_w(px(0.0)).whitespace_normal());
    if !repair.selected.is_folder_entry() {
        body = body.child(render_repair_kind_choices(panel, repair));
    }
    body.child(render_repair_path(panel, repair)).into_any_element()
}

#[inline(never)]
fn render_repair_kind_choices(panel: &AddAppFormPanel, repair: &RepairPanelDraft) -> AnyElement {
    let metrics = panel.metrics;
    let key = panel.key;
    let mount = panel.mount;
    let draft_id = panel.draft.label.entity_id();
    let file_root = panel.root.clone();
    let folder_root = panel.root.clone();
    let selected_for_file = repair.selected.clone();
    let selected_for_folder = repair.selected.clone();
    let current_kind = repair.replacement_kind;
    let token = repair.token;
    div()
        .flex()
        .flex_row()
        .gap_x(px(metrics.item_spacing_x))
        .items_center()
        .child(Label::new("Replacement type"))
        .child(
            Button::new("app-repair-kind-file")
                .label(if current_kind == multi_launcher::target_repair::FilesystemTargetKind::File {
                    "✓ File or application"
                } else {
                    "File or application"
                })
                .disabled(panel.pending)
                .on_click(move |_, window, app| {
                    let selected = selected_for_file.clone();
                    let _ = file_root.update(app, |root, cx| {
                        root.set_repair_kind(
                            key,
                            mount,
                            draft_id,
                            selected,
                            multi_launcher::target_repair::FilesystemTargetKind::File,
                            token,
                            window,
                            cx,
                        );
                    });
                }),
        )
        .child(
            Button::new("app-repair-kind-folder")
                .label(if current_kind == multi_launcher::target_repair::FilesystemTargetKind::Folder {
                    "✓ Folder"
                } else {
                    "Folder"
                })
                .disabled(panel.pending)
                .on_click(move |_, window, app| {
                    let selected = selected_for_folder.clone();
                    let _ = folder_root.update(app, |root, cx| {
                        root.set_repair_kind(
                            key,
                            mount,
                            draft_id,
                            selected,
                            multi_launcher::target_repair::FilesystemTargetKind::Folder,
                            token,
                            window,
                            cx,
                        );
                    });
                }),
        )
        .into_any_element()
}

#[inline(never)]
fn render_repair_path(panel: &AddAppFormPanel, repair: &RepairPanelDraft) -> AnyElement {
    let key = panel.key;
    let mount = panel.mount;
    let draft_id = panel.draft.label.entity_id();
    let replacement_id = panel.draft.path.entity_id();
    let browse_root = panel.root.clone();
    let selected_for_browse = repair.selected.clone();
    let current_kind = repair.replacement_kind;
    let token = repair.token;
    let chooser = match current_kind {
        multi_launcher::target_repair::FilesystemTargetKind::File => "Choose file…",
        multi_launcher::target_repair::FilesystemTargetKind::Folder => "Choose folder…",
    };
    div()
        .flex()
        .flex_col()
        .gap_y(px(panel.metrics.item_spacing_y))
        .child(Label::new("Replacement path"))
        .child(panel.draft.path.render("Replacement path", panel.pending))
        .child(
            Button::new("app-repair-browse")
                .label(chooser)
                .track_focus(&panel.browse_focus)
                .disabled(panel.pending)
                .on_click(move |_, window, app| {
                    let selected = selected_for_browse.clone();
                    let _ = browse_root.update(app, |root, cx| {
                        root.browse_repair_path(
                            draft_id,
                            replacement_id,
                            key,
                            mount,
                            selected,
                            current_kind,
                            token,
                            window,
                            cx,
                        );
                    });
                }),
        )
        .children(panel.status.clone().map(Label::new))
        .into_any_element()
}

#[inline(never)]
fn render_repair_footer(panel: &AddAppFormPanel, repair: &RepairPanelDraft) -> AnyElement {
    let metrics = panel.metrics;
    let key = panel.key;
    let mount = panel.mount;
    let draft_id = panel.draft.label.entity_id();
    let submit_root = panel.root.clone();
    let cancel_root = panel.root.clone();
    let selected_for_submit = repair.selected.clone();
    let current_kind = repair.replacement_kind;
    let token = repair.token;
    div()
        .flex()
        .flex_row()
        .flex_shrink_0()
        .gap_x(px(metrics.item_spacing_x))
        .child(
            Button::new("app-repair-confirm")
                .label("Confirm repair")
                .disabled(panel.pending)
                .on_click(move |_, window, app| {
                    let selected = selected_for_submit.clone();
                    let _ = submit_root.update(app, |root, cx| {
                        if root.app_editor.is_current_repair_form(
                            key,
                            mount,
                            draft_id,
                            &selected,
                            current_kind,
                            token,
                        ) {
                            root.submit_repair_target(key, mount, draft_id, window, cx);
                        }
                    });
                }),
        )
        .child(
            Button::new("app-repair-cancel")
                .label("Cancel")
                .disabled(panel.pending)
                .on_click(move |_, window, app| {
                    let _ = cancel_root.update(app, |root, cx| {
                        root.cancel_app_editor_form(key, mount, window, cx);
                    });
                }),
        )
        .into_any_element()
}

fn render_saved_catalog_group(
    catalog: &[CatalogAction],
    filter: &str,
    revision: u64,
    actions_version: u64,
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
        let selection = CatalogSelection {
            revision,
            actions_version,
            index,
            original: row.clone(),
        };
        let edit_selection = selection.clone();
        let repair_selection = selection.clone();
        let edit_root = root.clone();
        let repair_root = root.clone();
        let remove_root = root.clone();
        let edit_mount = mount;
        let repair_mount = mount;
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
                .child(Button::new(("app-catalog-repair", index)).label("Repair target…")
                    .disabled(pending || stale)
                    .on_click(move |_, window, app| {
                        let selection = repair_selection.clone();
                        let _ = repair_root.update(app, |root, cx| {
                            if root.app_editor.is_current_mount(repair_mount) {
                                root.repair_app_target(selection, window, cx);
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
        let actions_version = self.catalog_actions_version;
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
                    actions_version,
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
            + 3.0 * metrics.row_min_height
            + 6.0 * metrics.item_spacing_y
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
            .child(div().flex().gap_2().child(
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
            ).child(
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
            ))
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
            .child(div().flex().child(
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
            ));
        panel
    }
}

impl RenderOnce for AddAppFormPanel {
    fn render(self, _window: &mut Window, _app: &mut App) -> impl IntoElement {
        if let Some(repair) = self.draft.repair.as_ref() {
            return render_repair_form(&self, repair);
        }
        self.render_app_draft()
    }
}

impl AddAppFormPanel {
    #[inline(never)]
    fn render_app_draft(self) -> AnyElement {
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
        panel.into_any_element()
    }
}

#[derive(IntoElement)]
pub(super) struct AppEditorAttachedFrame {
    root: WeakEntity<RootWindow>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
}

impl RenderOnce for AppEditorAttachedFrame {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                if !root.floating_workspace_mount_is_current(self.key, self.mount, cx) {
                    return None;
                }
                match self.key {
                    FLOATING_KEY => root.render_app_editor_frame(window, cx, self.metrics, self.palette),
                    floating_workspace::FloatingWindowKey::AppEditorForm(_) => {
                        root.render_app_editor_form_frame(window, cx, self.metrics, self.palette)
                    }
                    _ => None,
                }
            })
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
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
    available: AppliedWindowSize,
    title_capture: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    window: &Window,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let rect = app_editor_frame_rect(rect, collapsed, available);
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
        geometry: rect.drag_visible_size(),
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
    #[test]
    fn app_editor_menu_toggles_only_an_idle_catalog() {
        use super::{AppEditorMenuAction::*, app_editor_menu_action};
        assert_eq!(app_editor_menu_action(false, false, false), Open);
        assert_eq!(app_editor_menu_action(true, false, false), Close);
        for open in [false, true] {
            assert_eq!(app_editor_menu_action(open, true, false), Keep);
            assert_eq!(app_editor_menu_action(open, false, true), Keep);
            assert_eq!(app_editor_menu_action(open, true, true), Keep);
        }
    }

    use super::{
        AddAppWrites, CatalogAction, CatalogReads, CatalogSelection, DraftMode, UsageRepairKeys,
        app_editor_frame_rect, app_editor_mount_matches, apply_usage_repair_keys, catalog_filter,
        catalog_matches, floating_mount_identity, repair_draft_matches,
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
    fn watched_catalog_preserves_add_and_fences_changed_edit_and_repair_drafts() {
        let original = CatalogAction {
            label: "same".into(), desc: "test".into(), action: "row".into(), args: None,
        };
        let rows = [original.clone(), original.clone()];
        let target = multi_launcher::actions::custom_action_row_target(&rows, 0).unwrap();
        let edit = DraftMode::Edit(target);
        assert!(!DraftMode::Add.stale_after_catalog_change(&[], 3));
        assert!(!edit.stale_after_catalog_change(&rows, 3));
        assert!(edit.stale_after_catalog_change(&rows[..1], 3));
        assert!(edit.stale_after_catalog_change(&[], 3));
        let repair = DraftMode::Repair {
            selected: multi_launcher::target_repair::SelectedTarget::Action {
                original, index: 0, actions_version: 3,
                allowed_kind: multi_launcher::target_repair::ActionTargetKind::FileOrFolder,
            },
            replacement_kind: multi_launcher::target_repair::FilesystemTargetKind::File,
            token: 8,
        };
        assert!(!repair.stale_after_catalog_change(&rows, 3));
        assert!(repair.stale_after_catalog_change(&rows, 4));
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
        let actions_version = multi_launcher::actions::actions_version();
        let selection = CatalogSelection {
            revision: 7,
            actions_version,
            index: 1,
            original: row,
        };
        assert!(selection.target(&rows, 8, actions_version, false).is_none());
        assert!(selection.target(&rows, 7, actions_version, true).is_none());
        assert!(selection
            .target(&rows, 7, actions_version.wrapping_add(1), false)
            .is_none());
        let target = selection
            .target(&rows, 7, actions_version, false)
            .unwrap();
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
    fn repair_form_matches_exact_saved_row_kind_and_presentation() {
        let action = CatalogAction {
            label: "Missing app".into(),
            desc: "saved".into(),
            action: "C:/missing/app.exe".into(),
            args: Some("--open".into()),
        };
        let selected = multi_launcher::target_repair::SelectedTarget::Action {
            original: action.clone(),
            index: 3,
            actions_version: 41,
            allowed_kind: multi_launcher::target_repair::ActionTargetKind::FileOrFolder,
        };
        let mode = DraftMode::Repair {
            selected: selected.clone(),
            replacement_kind: multi_launcher::target_repair::FilesystemTargetKind::File,
            token: 9,
        };
        assert!(repair_draft_matches(
            &mode,
            &selected,
            multi_launcher::target_repair::FilesystemTargetKind::File,
            9,
        ));
        assert!(!repair_draft_matches(
            &mode,
            &selected,
            multi_launcher::target_repair::FilesystemTargetKind::Folder,
            9,
        ));
        assert!(!repair_draft_matches(
            &mode,
            &selected,
            multi_launcher::target_repair::FilesystemTargetKind::File,
            10,
        ));
        let stale = multi_launcher::target_repair::SelectedTarget::Action {
            original: action,
            index: 3,
            actions_version: 42,
            allowed_kind: multi_launcher::target_repair::ActionTargetKind::FileOrFolder,
        };
        assert!(!repair_draft_matches(
            &mode,
            &stale,
            multi_launcher::target_repair::FilesystemTargetKind::File,
            9,
        ));
    }

    #[test]
    fn repaired_usage_readback_changes_only_the_two_path_keys() {
        let mut usage = std::collections::HashMap::from([
            ("C:/missing/app.exe".to_owned(), 4),
            ("folder:add:docs".to_owned(), 2),
            ("bookmark:remove:https://example.com".to_owned(), 7),
            ("C:/replacement/app.exe".to_owned(), 1),
        ]);
        apply_usage_repair_keys(
            &mut usage,
            UsageRepairKeys {
                old_key: "C:/missing/app.exe".into(),
                old_count: None,
                new_key: "C:/replacement/app.exe".into(),
                new_count: Some(5),
            },
        );
        assert!(!usage.contains_key("C:/missing/app.exe"));
        assert_eq!(usage.get("C:/replacement/app.exe"), Some(&5));
        assert_eq!(usage.get("folder:add:docs"), Some(&2));
        assert_eq!(usage.get("bookmark:remove:https://example.com"), Some(&7));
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
        // A new draft has a new window identity, but shares the committed
        // Add Action preference independently of the catalog.
        let tool = super::docked_utility_sizes::utility_key;
        assert_eq!(tool(first_form_key), tool(replacement_key));
        assert_eq!(tool(replacement_key).unwrap().as_str(), "add-action");
        assert_eq!(tool(super::FLOATING_KEY).unwrap().as_str(), "custom-apps");
        let saved = super::PreferredWindowSize { width: 735., height: 518. };
        workspace.seed_preferred_size(replacement_key, saved);
        assert_eq!(workspace.preferred_size(replacement_key, super::FORM_FLOATING_DEFAULT_SIZE), saved);
        assert_eq!(workspace.preferred_size(super::FLOATING_KEY, super::FLOATING_DEFAULT_SIZE), catalog_size);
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
        let available = super::AppliedWindowSize { width: 1200., height: 800. };
        let collapsed = app_editor_frame_rect(rect, true, available);
        assert_eq!(collapsed.fitted.height, super::FLOATING_TITLE_HEIGHT);
        assert_eq!(collapsed.requested.height, rect.requested.height);
        let expanded = app_editor_frame_rect(collapsed, false, available);
        assert_eq!(expanded.fitted.height, rect.fitted.height);
        let compact = super::AppliedWindowSize { width: 500., height: 310. };
        let clipped = app_editor_frame_rect(collapsed, false, compact);
        assert_eq!(clipped.fitted.height, compact.height);
        assert_eq!(clipped.requested, rect.requested);
        assert_eq!(app_editor_frame_rect(clipped, false, available).fitted, rect.fitted);
    }
}
