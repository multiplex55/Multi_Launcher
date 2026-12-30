//! Attached Explorer Tabs saved-list editor. Only explicit Save publishes a document.
use super::*;
use floating_workspace::{FloatingWindowKey, MountIdentity, PointerKind};
use gpui_kit::base::Selectable as _;
use multi_launcher::plugins::folders::{self, FolderEntry, SavedFoldersSnapshot};
use multi_launcher::{
    commands::ExplorerTabsCommand,
    explorer_tabs::{
        ExplorerTabsJob, ExplorerTabsJobState, ExplorerTabsReport, FolderListId,
        FolderListRunSnapshot, FolderListStore, FolderPath, SavedFolderList,
    },
    platform::app_data::AppDataRoot,
    plugin::Plugin,
    plugins::ExplorerTabsManager,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc};
use utility_host::HostedUtility;
use utility_mount::{MountOwner, MountReceipt};

mod jump;

#[derive(Default)]
pub(super) struct Host {
    pub(super) owner: MountOwner,
    pub(super) popup: Option<utility_mount::UtilityPopup>,
    pub(super) retiring: Vec<RetiringHashWindow>,
}

impl Host {
    pub(super) fn blocks_close(&self) -> bool {
        self.retiring
            .iter()
            .any(|window| window.native_window.is_none_or(native_window_is_valid))
    }
}

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::ExplorerTabs;
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.,
    height: 240.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2400.,
    height: 1600.,
};
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 640.,
    height: 520.,
};

pub(super) fn provider_is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    matches!(
        parse_action(action),
        Ok(Command::ExplorerTabs(ExplorerTabsCommand::Open))
    ) && search_providers::search_routed(
        [&ExplorerTabsManager as &dyn Plugin],
        query,
        enabled,
        capabilities,
    )
    .into_iter()
    .any(|(name, current)| name == ExplorerTabsManager.name() && current == *action)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Draft {
    name: String,
    folders: Vec<String>,
}

impl Draft {
    fn dirty(&self, baseline: Option<&SavedFolderList>) -> bool {
        match baseline {
            Some(saved) => {
                self.name != saved.name()
                    || self
                        .folders
                        .iter()
                        .map(String::as_str)
                        .ne(saved.folders().iter().map(FolderPath::as_str))
            }
            None => !self.name.is_empty() || !self.folders.is_empty(),
        }
    }

    fn save(
        &self,
        baseline: Option<&SavedFolderList>,
        store: &mut FolderListStore,
    ) -> Result<FolderListId, String> {
        let folders = self
            .folders
            .iter()
            .map(|path| {
                FolderPath::parse(path).map_err(|error| format!("Invalid folder path: {error:?}"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(saved) = baseline {
            if store.lists().iter().find(|list| list.id() == saved.id()) != Some(saved) {
                return Err("Saved list changed; reload before saving".into());
            }
            store
                .update(saved.id(), self.name.clone(), folders)
                .map_err(|e| e.to_string())?;
            Ok(saved.id())
        } else {
            store
                .create(self.name.clone(), folders)
                .map_err(|e| e.to_string())
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Replacement {
    New,
    Select(FolderListId),
    Delete(FolderListId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Receipt {
    mount: MountIdentity,
    revision: u64,
}

#[derive(Clone)]
enum Intent {
    Replace(Replacement),
    Save,
    Discard,
    Cancel,
    Add,
    OpenPicker,
    RefreshPicker(u64),
    ClosePicker(u64),
    PickFolder(u64, usize),
    MovePicker(u64, isize),
    Remove(usize),
    Move(usize, usize),
    Reload,
    Reorder(FolderListId, usize, Vec<FolderListId>, SavedFolderList),
    Delete,
    ConfirmDelete(FolderListId),
    Run(FolderListId),
    CancelRun(u64),
}

struct SavedFolderPicker {
    incarnation: u64,
    basis: PickerBasis,
    query: Entity<InputState>,
    _subscription: Subscription,
    scroll: gpui_kit::UniformListScrollHandle,
    snapshot: Option<SavedFoldersSnapshot>,
    selected: Option<usize>,
    error: Option<String>,
    result_focus: Rc<RefCell<HashMap<usize, FocusHandle>>>,
    navigation_focus: Option<usize>,
}

#[derive(Clone)]
struct PickerBasis {
    draft: Draft,
    baseline: Option<FolderListId>,
    revision: u64,
}

impl PickerBasis {
    fn append(
        &self,
        current: &mut Draft,
        baseline: Option<FolderListId>,
        revision: u64,
        path: &str,
        snapshot: &SavedFoldersSnapshot,
        index: usize,
    ) -> Result<(), String> {
        if self.draft != *current || self.baseline != baseline || self.revision != revision {
            return Err("The draft changed; refresh the picker".into());
        }
        if current.folders.len() >= 32 {
            return Err("A list can contain at most 32 folders".into());
        }
        let folder = checked_picker_folder(path, snapshot, index)?;
        current.folders.push(folder.as_str().to_owned());
        Ok(())
    }
}

const PICKER_ROW_HEIGHT: f32 = 30.;

fn picker_result_labels(entry: &FolderEntry) -> (String, String) {
    let format_row = |label: &str, alias: Option<&str>, path: &str| match alias {
        Some(alias) => format!("{label} ({alias}) — {path}"),
        None => format!("{label} — {path}"),
    };
    let alias = entry.alias.as_deref();
    let visible = format_row(
        &entry.label.chars().take(64).collect::<String>(),
        alias
            .map(|s| s.chars().take(32).collect::<String>())
            .as_deref(),
        &entry.path.chars().take(80).collect::<String>(),
    );
    (visible, format_row(&entry.label, alias, &entry.path))
}

fn folder_matches(entry: &FolderEntry, query: &str) -> bool {
    entry.label.to_lowercase().contains(query)
        || entry.path.to_lowercase().contains(query)
        || entry
            .alias
            .as_deref()
            .unwrap_or("")
            .to_lowercase()
            .contains(query)
}

fn picker_position(matches: &[usize], selected: Option<usize>, delta: isize) -> Option<usize> {
    if matches.is_empty() || delta == 0 {
        return None;
    }
    let position = match selected.and_then(|index| matches.iter().position(|value| *value == index))
    {
        Some(current) => current.saturating_add_signed(delta).min(matches.len() - 1),
        None if delta < 0 => matches.len() - 1,
        None => 0,
    };
    Some(matches[position])
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PickerKey {
    Move(isize),
    Choose,
}

fn picker_result_key(
    key: &str,
    held: bool,
    focused: Option<usize>,
    matches: &[usize],
) -> Option<PickerKey> {
    if !focused.is_some_and(|index| matches.contains(&index)) {
        return None;
    }
    match key {
        "down" => Some(PickerKey::Move(1)),
        "up" => Some(PickerKey::Move(-1)),
        "pagedown" => Some(PickerKey::Move(8)),
        "pageup" => Some(PickerKey::Move(-8)),
        "enter" if !held => Some(PickerKey::Choose),
        _ => None,
    }
}

fn picker_current(current: Option<u64>, captured: u64) -> bool {
    current == Some(captured)
}

fn checked_picker_folder(
    path: &str,
    snapshot: &SavedFoldersSnapshot,
    index: usize,
) -> Result<FolderPath, String> {
    let selected = snapshot
        .entries()
        .get(index)
        .ok_or("Saved folder is unavailable")?;
    if snapshot
        .entries()
        .iter()
        .filter(|entry| *entry == selected)
        .count()
        != 1
    {
        return Err("This saved folder is ambiguous".into());
    }
    let current = folders::saved_folders_snapshot(path).map_err(|error| error.to_string())?;
    if current.version() != snapshot.version() || current.entries() != snapshot.entries() {
        return Err("Saved folders changed; refresh the picker".into());
    }
    let entry = folders::revalidate_saved_folder(path, snapshot, index)
        .map_err(|error| error.to_string())?;
    FolderPath::parse(&entry.path).map_err(|error| format!("Invalid folder path: {error:?}"))
}

#[derive(Default)]
struct Decision(Option<Replacement>);

#[derive(Debug, PartialEq, Eq)]
enum EscapeAction {
    Consume,
    CancelDecision,
    Close,
}

impl Decision {
    fn escape(&self, latched: &mut bool, held: bool, saving: bool) -> EscapeAction {
        if held || *latched {
            return EscapeAction::Consume;
        }
        *latched = true;
        if saving {
            EscapeAction::Consume
        } else if self.0.is_some() {
            EscapeAction::CancelDecision
        } else {
            EscapeAction::Close
        }
    }

    fn request(&mut self, next: Replacement, dirty: bool) -> Option<Replacement> {
        if dirty {
            self.0 = Some(next);
            None
        } else {
            Some(next)
        }
    }

    fn cancel(&mut self) {
        self.0 = None;
    }
}

impl Receipt {
    fn accepts(self, active: bool, current: Self) -> bool {
        active && self == current
    }
}

struct Editor {
    baseline: Option<SavedFolderList>,
    name: Entity<InputState>,
    folders: Vec<Entity<InputState>>,
    decision: Decision,
    subscriptions: Vec<Subscription>,
}

#[derive(Clone, Copy)]
enum HostFocus {
    Pane,
    Name,
    Folder(usize),
    Picker,
}

struct TransferSource {
    host: WindowId,
    gesture: hash_dock::Gesture,
    popout: bool,
    mount: MountIdentity,
    focus: FocusHandle,
}

impl TransferSource {
    fn dock_mount_is_current(&self, workspace: &floating_workspace::FloatingWorkspace) -> bool {
        !self.popout && workspace.is_mounted(KEY, self.mount)
    }
}

struct Run {
    id: u64,
    snapshot: FolderListRunSnapshot,
    active: bool,
    cancelling: bool,
    report: Option<ExplorerTabsReport>,
    failed: bool,
    permit: Option<EffectPermit>,
}

fn launch_rejection(
    draft_current: bool,
    foreground_owner: bool,
    modal: bool,
) -> Option<&'static str> {
    if !draft_current {
        Some("Draft changed; save before running")
    } else if !foreground_owner || modal {
        Some("Explorer Tabs launch cancelled because its window is no longer active")
    } else {
        None
    }
}

fn outcome_label(outcome: multi_launcher::explorer_tabs::OperationOutcome) -> &'static str {
    use multi_launcher::explorer_tabs::{OperationFailure as Failure, OperationOutcome as Outcome};
    match outcome {
        Outcome::Running => "Opening folders",
        Outcome::Completed => "Completed",
        Outcome::Cancelled => "Cancelled",
        Outcome::DeadlineExpired => "Timed out",
        Outcome::Failed(failure) => match failure {
            Failure::SnapshotIncomplete(_) => "Could not verify Explorer state",
            Failure::TargetChanged | Failure::ShellBindingChanged => "The Explorer window changed",
            Failure::WrongTargetEvidence
            | Failure::WrongRequestEvidence
            | Failure::UnexpectedTabOrdinal
            | Failure::ReusedTabIdentity
            | Failure::StaleRequestResult
            | Failure::UnexpectedObservation => "Could not verify the requested tabs",
            Failure::WrongFolder => "A tab showed a different folder",
            Failure::FolderIdentityUnavailable => "Could not verify a folder",
            Failure::RequestRejected => "Explorer rejected a request",
            Failure::FinalVerificationFailed => "Final tab verification failed",
            Failure::CapabilityUnavailable => "Explorer capability unavailable",
            Failure::NativeOperationFailed => "Explorer operation failed",
        },
    }
}

trait RunDriver {
    fn set_wake(&mut self, wake: Arc<dyn Fn() + Send + Sync>);
    fn start(
        &mut self,
        request: multi_launcher::explorer_tabs::FolderTabRequest,
    ) -> Result<u64, multi_launcher::explorer_tabs::ExplorerTabsStartError>;
    fn poll(&mut self) -> ExplorerTabsJobState<'_>;
    fn cancel(&self);
}

impl RunDriver for ExplorerTabsJob {
    fn set_wake(&mut self, wake: Arc<dyn Fn() + Send + Sync>) {
        self.set_wake(wake);
    }
    fn start(
        &mut self,
        request: multi_launcher::explorer_tabs::FolderTabRequest,
    ) -> Result<u64, multi_launcher::explorer_tabs::ExplorerTabsStartError> {
        self.start(request, std::time::Duration::from_secs(30))
    }
    fn poll(&mut self) -> ExplorerTabsJobState<'_> {
        self.poll()
    }
    fn cancel(&self) {
        self.cancel();
    }
}

impl Run {
    fn observe(&mut self, state: ExplorerTabsJobState<'_>) {
        if !self.active {
            return;
        }
        match state {
            ExplorerTabsJobState::Running { id, progress } if id == self.id => {
                self.report = progress.map(|report| ExplorerTabsReport {
                    operation: report.clone(),
                    diagnostic: None,
                });
            }
            ExplorerTabsJobState::Finished { id, report } if id == self.id => {
                self.report = Some(report.clone());
                self.active = false;
                self.cancelling = false;
            }
            ExplorerTabsJobState::WorkerFailed { id } if id == self.id => {
                self.active = false;
                self.cancelling = false;
                self.failed = true;
            }
            ExplorerTabsJobState::Idle => {
                self.active = false;
                self.cancelling = false;
                self.failed = true;
            }
            _ => {}
        }
        if !self.active {
            drop(self.permit.take());
        }
    }

    fn request_cancel(&mut self, captured: u64, state: ExplorerTabsJobState<'_>) -> bool {
        if self.active
            && self.id == captured
            && matches!(state, ExplorerTabsJobState::Running { id, .. } if id == captured)
        {
            self.cancelling = true;
            true
        } else {
            false
        }
    }
}

#[derive(Clone)]
enum ListMutation {
    Delete(SavedFolderList),
    Reorder(FolderListId, usize, Vec<FolderListId>, SavedFolderList),
}

impl ListMutation {
    fn apply(&self, store: &mut FolderListStore) -> Result<(), String> {
        match self {
            Self::Delete(basis) => {
                if store.lists().iter().find(|list| list.id() == basis.id()) != Some(basis) {
                    return Err("Saved list changed; reload before deleting".into());
                }
                store.remove(basis.id()).map_err(|error| error.to_string())
            }
            Self::Reorder(id, index, order, basis) => {
                if !store
                    .lists()
                    .iter()
                    .map(SavedFolderList::id)
                    .eq(order.iter().copied())
                    || store.lists().iter().find(|list| list.id() == *id) != Some(basis)
                {
                    return Err("Saved lists changed; reload before reordering".into());
                }
                store
                    .reorder(*id, *index)
                    .map_err(|error| error.to_string())
            }
        }
    }
}

impl Editor {
    fn watch(field: &Entity<InputState>, cx: &mut Context<ExplorerTabsView>) -> Subscription {
        cx.subscribe(field, |view, source, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && (view.editor.name == source
                    || view.editor.folders.iter().any(|field| field == &source))
            {
                view.draft_revision = view.draft_revision.wrapping_add(1);
                cx.notify();
            }
        })
    }

    fn field(
        value: &str,
        limit: usize,
        window: &mut Window,
        cx: &mut Context<ExplorerTabsView>,
    ) -> Entity<InputState> {
        cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(value.to_owned())
                .validate(move |value, _| value.chars().count() <= limit)
        })
    }

    fn new(
        saved: Option<&SavedFolderList>,
        window: &mut Window,
        cx: &mut Context<ExplorerTabsView>,
    ) -> Self {
        let mut editor = Self {
            baseline: saved.cloned(),
            name: Self::field(saved.map_or("", SavedFolderList::name), 128, window, cx),
            folders: saved
                .into_iter()
                .flat_map(SavedFolderList::folders)
                .map(|path| Self::field(path.as_str(), 32767, window, cx))
                .collect(),
            decision: Decision::default(),
            subscriptions: Vec::new(),
        };
        editor.subscriptions.push(Self::watch(&editor.name, cx));
        for field in &editor.folders {
            editor.subscriptions.push(Self::watch(field, cx));
        }
        editor
    }

    fn restore(
        baseline: Option<SavedFolderList>,
        draft: Draft,
        decision: Option<Replacement>,
        window: &mut Window,
        cx: &mut Context<ExplorerTabsView>,
    ) -> Self {
        let name = Self::field(&draft.name, 128, window, cx);
        let folders = draft
            .folders
            .iter()
            .map(|path| Self::field(path, 32767, window, cx))
            .collect::<Vec<_>>();
        let mut subscriptions = vec![Self::watch(&name, cx)];
        subscriptions.extend(folders.iter().map(|field| Self::watch(field, cx)));
        Self {
            baseline,
            name,
            folders,
            decision: Decision(decision),
            subscriptions,
        }
    }

    fn draft(&self, cx: &App) -> Draft {
        Draft {
            name: self.name.read(cx).value().to_string(),
            folders: self
                .folders
                .iter()
                .map(|field| field.read(cx).value().to_string())
                .collect(),
        }
    }

    fn dirty(&self, cx: &App) -> bool {
        self.draft(cx).dirty(self.baseline.as_ref())
    }
}

pub(super) struct ExplorerTabsView {
    pub(super) open: bool,
    pub(super) mount: MountIdentity,
    pub(super) resize_focus: FocusHandle,
    focus: FocusHandle,
    popout_focus: FocusHandle,
    owner: MountOwner,
    mount_receipt: MountReceipt,
    host: WindowId,
    native: Option<NativeWindow>,
    pub(super) popout: bool,
    rehosting: bool,
    transfer_source: Option<TransferSource>,
    restore_focus: Option<HostFocus>,
    remembered_popout_pending: bool,
    presentation_error: Option<String>,
    root: WeakEntity<RootWindow>,
    admission: Arc<RestartAdmission>,
    profile: AppDataRoot,
    store: Option<FolderListStore>,
    editor: Editor,
    picker: Option<SavedFolderPicker>,
    notice: Option<String>,
    revision: u64,
    draft_revision: u64,
    loading: bool,
    saving: bool,
    starting: bool,
    job: Box<dyn RunDriver>,
    run: Option<Run>,
    jump: jump::Paint,
    body_scroll: ScrollHandle,
}

impl ExplorerTabsView {
    fn new(
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        profile: AppDataRoot,
        mount: MountIdentity,
        owner: MountOwner,
        mount_receipt: MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut view = Self {
            open: true,
            mount,
            root,
            admission,
            profile,
            resize_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
            popout_focus: cx.focus_handle(),
            owner,
            mount_receipt,
            host: window.window_handle().window_id(),
            native: checked_native_window(window).ok().flatten(),
            popout: false,
            rehosting: false,
            transfer_source: None,
            restore_focus: None,
            remembered_popout_pending: false,
            presentation_error: None,
            store: None,
            editor: Editor::new(None, window, cx),
            picker: None,
            notice: None,
            revision: 0,
            draft_revision: 0,
            loading: false,
            saving: false,
            starting: false,
            job: Box::new(ExplorerTabsJob::default()),
            run: None,
            jump: jump::Paint::default(),
            body_scroll: ScrollHandle::new(),
        };
        view.load(window, cx);
        view
    }

    pub(super) fn restart_blocker(&self, cx: &App) -> Option<&'static str> {
        if self.run.as_ref().is_some_and(|run| run.active) || self.starting {
            Some("Explorer Tabs has an active or pending operation.")
        } else if self.saving {
            Some("Explorer Tabs is saving a folder list.")
        } else if self.editor.dirty(cx) || self.editor.decision.0.is_some() || self.picker.is_some()
        {
            Some("Explorer Tabs has an unsaved list draft.")
        } else {
            None
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open && !self.owns_focus(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open
            && (self.focus.contains_focused(window, cx)
                || self.resize_focus.is_focused(window)
                || (!self.popout && self.popout_focus.is_focused(window)))
    }

    pub(super) fn focus_dock_anchor(
        &self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self.is_mounted_in(window.window_handle().window_id(), false)
            || !receipt.matches(&self.mount_receipt)
            || !receipt.is_current()
        {
            return false;
        }
        // The attached pane may not have painted since the source was replaced.
        self.focus.focus(window, cx);
        self.focus.is_focused(window)
    }

    pub(super) fn is_mounted_in(&self, host: WindowId, popout: bool) -> bool {
        self.open && self.mount_receipt.is_current() && self.host == host && self.popout == popout
    }

    fn composing(&self, cx: &App) -> bool {
        self.editor.name.read(cx).has_active_composition()
            || self
                .editor
                .folders
                .iter()
                .any(|field| field.read(cx).has_active_composition())
            || self
                .picker
                .as_ref()
                .is_some_and(|picker| picker.query.read(cx).has_active_composition())
    }

    fn transfer_ready(&self, cx: &App) -> bool {
        self.open
            && self.mount_receipt.is_current()
            && !self.rehosting
            && !self.loading
            && !self.saving
            && !self.starting
            && !self.run.as_ref().is_some_and(|run| run.active)
            && self.editor.decision.0.is_none()
            && !self.composing(cx)
    }

    fn focus_role(&self, window: &Window, cx: &App) -> HostFocus {
        if self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.query.read(cx).focus_handle(cx).is_focused(window))
        {
            HostFocus::Picker
        } else if self
            .editor
            .name
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            HostFocus::Name
        } else if let Some(index) = self
            .editor
            .folders
            .iter()
            .position(|field| field.read(cx).focus_handle(cx).is_focused(window))
        {
            HostFocus::Folder(index)
        } else {
            HostFocus::Pane
        }
    }

    fn restore_host_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = match self.restore_focus.take() {
            Some(HostFocus::Picker) => self
                .picker
                .as_ref()
                .map(|p| p.query.read(cx).focus_handle(cx)),
            Some(HostFocus::Name) => Some(self.editor.name.read(cx).focus_handle(cx)),
            Some(HostFocus::Folder(index)) => self
                .editor
                .folders
                .get(index)
                .map(|field| field.read(cx).focus_handle(cx)),
            _ => None,
        };
        focus
            .unwrap_or_else(|| self.focus.clone())
            .focus(window, cx);
        cx.notify();
    }

    fn replace_host(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let restoring_source = self.transfer_source.as_ref().is_some_and(|source| {
            source.host == host.window_id()
                && native == Some(source.gesture.source)
                && window.is_window_active()
                && current_foreground_identity() == Some(source.gesture.source.identity)
        });
        let draft = self.editor.draft(cx);
        let baseline = self.editor.baseline.clone();
        let decision = self.editor.decision.0;
        let picker_query = self
            .picker
            .as_ref()
            .map(|picker| picker.query.read(cx).value().to_string());
        self.mount_receipt = self.owner.attach();
        self.mount = MountIdentity {
            generation: self.mount_receipt.generation(),
            session_epoch: self.mount_receipt.owner_identity(),
        };
        self.host = host.window_id();
        self.native = native;
        self.revision = self.revision.wrapping_add(1);
        self.focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        self.popout_focus = cx.focus_handle();
        self.editor = Editor::restore(baseline, draft, decision, window, cx);
        if let Some(query) = picker_query {
            let query = Editor::field(&query, 256, window, cx);
            let subscription = Self::watch_picker(&query, cx);
            if let Some(picker) = self.picker.as_mut() {
                picker.query = query;
                picker._subscription = subscription;
                picker.scroll = gpui_kit::UniformListScrollHandle::new();
                picker.result_focus = Rc::new(RefCell::new(HashMap::new()));
                picker.navigation_focus = None;
            }
        }
        self.jump = jump::Paint::default();
        self.body_scroll = ScrollHandle::new();
        if restoring_source {
            self.restore_host_focus(window, cx);
        }
        cx.notify();
    }

    fn request_rehost(
        &mut self,
        expected: &MountReceipt,
        popout: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.mount_receipt.matches(expected)
            || self.popout != popout
            || !self.transfer_ready(cx)
            || !self.current(self.receipt(), window, cx)
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.owns_focus(window, cx)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let Some(source) = self.native.filter(|n| {
            native_window_is_valid(*n) && current_foreground_identity() == Some(n.identity)
        }) else {
            return;
        };
        let root_state = root.read(cx);
        if !self.popout
            && (root_state.floating_workspace.focused_window() != Some(KEY)
                || root_state.root_menu_or_dialog_open(&window.context_stack())
                || !root_state.external_owner_is_current(window.focused(cx).as_ref(), window, cx))
        {
            return;
        }
        let gesture = hash_dock::Gesture {
            source,
            foreground_authorized: true,
            visibility_revision: root_state
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        let Some(source_focus) = window.focused(cx) else {
            return;
        };
        let target = !self.popout;
        let outgoing_focus = target.then(|| source_focus.clone());
        self.restore_focus = Some(self.focus_role(window, cx));
        let receipt = self.mount_receipt.clone();
        self.rehosting = true;
        self.transfer_source = Some(TransferSource {
            host: self.host,
            gesture,
            popout: self.popout,
            mount: self.mount,
            focus: source_focus,
        });
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_hosted_rehost_with_focus::<ExplorerTabsView>(
                    target,
                    Some(gesture),
                    receipt,
                    None,
                    None,
                    outgoing_focus,
                    cx,
                );
            });
        })
        .detach();
        cx.notify();
    }

    fn receipt(&self) -> Receipt {
        Receipt {
            mount: self.mount,
            revision: self.revision,
        }
    }

    fn current(&self, receipt: Receipt, window: &Window, cx: &Context<Self>) -> bool {
        self.owned(receipt, window, cx) && !self.rehosting && !self.admission.is_fenced()
    }

    fn owned(&self, receipt: Receipt, window: &Window, cx: &Context<Self>) -> bool {
        receipt.accepts(self.open && self.mount_receipt.is_current(), self.receipt())
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                self.host_current_in_root(root, window)
                    && root
                        .explorer_tabs_view
                        .as_ref()
                        .is_some_and(|owner| owner.entity_id() == cx.entity_id())
            })
    }

    fn host_current_in_root(&self, root: &RootWindow, window: &Window) -> bool {
        self.open
            && self.mount_receipt.is_current()
            && self.host == window.window_handle().window_id()
            && self
                .native
                .is_none_or(|native| checked_native_window(window).ok().flatten() == Some(native))
            && if self.popout {
                root.explorer_tabs_host.popup.as_ref().is_some_and(|popup| {
                    popup.window.window_id() == self.host && popup.native == self.native
                })
            } else {
                root.root_window
                    .is_some_and(|host| host.window_id() == self.host)
                    && root.floating_workspace.is_mounted(KEY, self.mount)
            }
    }

    // Focus and foreground authority are required to initiate a write. An admitted
    // save must still return its checked document if focus moves to another pane.
    fn can_start_save(&self, window: &mut Window, cx: &Context<Self>) -> bool {
        if !window.is_window_active() || window.has_active_prompt() || !self.owns_focus(window, cx)
        {
            return false;
        }
        let Some(root) = self.root.upgrade() else {
            return false;
        };
        let root = root.read(cx);
        self.current(self.receipt(), window, cx)
            && self.native.is_some()
            && checked_active_dialog_owner(window).is_ok_and(|native| native == self.native)
            && if self.popout {
                true
            } else {
                root.floating_workspace.focused_window() == Some(KEY)
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                    && root.floating_workspace_host_is_current()
            }
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(permit) = self.admission.admit() else {
            return;
        };
        self.loading = true;
        let profile = self.profile.clone();
        let receipt = self.receipt();
        let task = cx
            .background_executor()
            .spawn(async move { FolderListStore::open(&profile) });
        cx.spawn_in(window, async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update_in(cx, |view, window, cx| {
                if !view.loading || !view.owned(receipt, window, cx) {
                    return;
                }
                view.loading = false;
                view.revision = view.revision.wrapping_add(1);
                match result {
                    Ok(store) => {
                        view.store = Some(store);
                        view.notice = None;
                        view.editor = Editor::new(None, window, cx);
                    }
                    Err(error) => view.notice = Some(error.to_string()),
                }
                if std::mem::take(&mut view.remembered_popout_pending) {
                    let receipt = view.mount_receipt.clone();
                    view.request_rehost(&receipt, false, window, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn replace(&mut self, next: Replacement, window: &mut Window, cx: &mut Context<Self>) {
        let saved = match next {
            Replacement::New => None,
            Replacement::Delete(_) => return,
            Replacement::Select(id) => {
                let Some(saved) = self
                    .store
                    .as_ref()
                    .and_then(|s| s.lists().iter().find(|l| l.id() == id))
                else {
                    self.notice = Some("Saved list changed; reload before selecting".into());
                    return;
                };
                Some(saved)
            }
        };
        self.editor = Editor::new(saved, window, cx);
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let Some(mut store) = self.store.take() else {
            self.notice = Some("Folder list storage is unavailable".into());
            return;
        };
        let draft = self.editor.draft(cx);
        let baseline = self.editor.baseline.clone();
        let receipt = self.receipt();
        self.saving = true;
        // Move the originally opened document, including its disk digest, to the worker.
        // A reopen here would silently authorize overwriting an external edit.
        let task = cx.background_executor().spawn(async move {
            let result = draft.save(baseline.as_ref(), &mut store);
            (store, result, draft)
        });
        cx.spawn_in(window, async move |weak, cx| {
            let _permit = permit;
            let (store, result, issued) = task.await;
            let _ = weak.update_in(cx, |view, window, cx| {
                if !view.saving || !view.owned(receipt, window, cx) {
                    return;
                }
                view.saving = false;
                view.store = Some(store);
                view.revision = view.revision.wrapping_add(1);
                match result {
                    Ok(id) => {
                        view.notice = Some("Saved folder list".into());
                        if issued == view.editor.draft(cx) {
                            let next = view
                                .editor
                                .decision
                                .0
                                .take()
                                .unwrap_or(Replacement::Select(id));
                            if matches!(next, Replacement::Delete(_)) {
                                view.editor.decision.0 = Some(next);
                            } else {
                                view.replace(next, window, cx);
                            }
                        } else {
                            // A late input event must never be replaced by the saved snapshot.
                            view.editor.baseline = view
                                .store
                                .as_ref()
                                .and_then(|s| s.lists().iter().find(|l| l.id() == id))
                                .cloned();
                            view.editor.decision.cancel();
                        }
                    }
                    Err(error) => view.notice = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn mutate_lists(
        &mut self,
        mutation: ListMutation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let Some(mut store) = self.store.take() else {
            self.notice = Some("Folder list storage is unavailable".into());
            return;
        };
        let deleting = matches!(mutation, ListMutation::Delete(_));
        let issued = deleting.then(|| self.editor.draft(cx));
        let receipt = self.receipt();
        self.saving = true;
        let task = cx.background_executor().spawn(async move {
            let result = mutation.apply(&mut store);
            (store, result)
        });
        cx.spawn_in(window, async move |weak, cx| {
            let _permit = permit;
            let (store, result) = task.await;
            let _ = weak.update_in(cx, |view, window, cx| {
                if !view.saving || !view.owned(receipt, window, cx) {
                    return;
                }
                view.saving = false;
                view.store = Some(store);
                view.revision = view.revision.wrapping_add(1);
                match result {
                    Ok(()) if deleting => {
                        if issued.as_ref() == Some(&view.editor.draft(cx)) {
                            view.editor = Editor::new(None, window, cx);
                        } else {
                            view.editor.baseline = None;
                            view.editor.decision.cancel();
                        }
                        view.notice = Some("Deleted folder list".into());
                    }
                    Ok(()) => view.notice = Some("Reordered folder lists".into()),
                    Err(error) => {
                        view.editor.decision.cancel();
                        view.notice = Some(error);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_saved(&mut self, id: FolderListId, window: &mut Window, cx: &mut Context<Self>) {
        if self.run.as_ref().is_some_and(|run| run.active) || self.editor.dirty(cx) {
            return;
        }
        let Some(basis) = self.editor.baseline.clone().filter(|list| list.id() == id) else {
            return;
        };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let profile = self.profile.clone();
        let receipt = self.receipt();
        self.starting = true;
        let task = cx.background_executor().spawn(async move {
            let store = FolderListStore::open(&profile).map_err(|error| error.to_string())?;
            if store.lists().iter().find(|list| list.id() == id) != Some(&basis) {
                return Err("Saved list changed; reload before running".to_owned());
            }
            store.launch_snapshot(id).map_err(|error| error.to_string())
        });
        cx.spawn_in(window, async move |weak, cx| {
            let result = task.await;
            let _ = weak.update_in(cx, |view, window, cx| {
                if !view.starting || !view.owned(receipt, window, cx) {
                    return;
                }
                view.starting = false;
                let draft_current = !view.editor.dirty(cx)
                    && view
                        .editor
                        .baseline
                        .as_ref()
                        .is_some_and(|list| list.id() == id);
                let modal = window.has_active_dialog(cx) || window.has_active_prompt();
                let foreground_owner = view.can_start_save(window, cx);
                if let Some(reason) = launch_rejection(draft_current, foreground_owner, modal) {
                    view.notice = Some(reason.into());
                    cx.notify();
                    return;
                }
                match result {
                    Ok(snapshot) => view.start_snapshot(snapshot, permit, cx),
                    Err(error) => view.notice = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn start_snapshot(
        &mut self,
        snapshot: FolderListRunSnapshot,
        permit: EffectPermit,
        cx: &mut Context<Self>,
    ) {
        let wake = Arc::new(HashWakeSignal::default());
        let signal = wake.clone();
        self.job.set_wake(Arc::new(move || signal.notify()));
        match self.job.start(snapshot.request().clone()) {
            Ok(id) => {
                self.run = Some(Run {
                    id,
                    snapshot,
                    active: true,
                    cancelling: false,
                    report: None,
                    failed: false,
                    permit: Some(permit),
                });
                self.notice = Some("Opening the saved folder list".into());
                // The driver may publish its final update just before its thread retires.
                // Keep the owner alive until poll observes retirement, including while hidden.
                cx.spawn(async move |weak, cx| {
                    loop {
                        let active = weak
                            .update(cx, |view, cx| view.poll_run(id, cx))
                            .unwrap_or(false);
                        if !active {
                            break;
                        }
                        // A failed worker may exit without publishing a wake. The
                        // fallback also observes retirement after the final wake.
                        let mut notified = std::pin::pin!(wake.wait());
                        let mut fallback = std::pin::pin!(
                            cx.background_executor()
                                .timer(std::time::Duration::from_millis(100))
                        );
                        let open = std::future::poll_fn(|task| {
                            if let std::task::Poll::Ready(open) =
                                std::future::Future::poll(notified.as_mut(), task)
                            {
                                return std::task::Poll::Ready(open);
                            }
                            std::future::Future::poll(fallback.as_mut(), task).map(|_| true)
                        })
                        .await;
                        if !open {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(error) => self.notice = Some(format!("Cannot start Explorer Tabs: {error:?}")),
        }
    }

    fn poll_run(&mut self, id: u64, cx: &mut Context<Self>) -> bool {
        let Some(run) = self.run.as_mut().filter(|run| run.id == id && run.active) else {
            return false;
        };
        run.observe(self.job.poll());
        cx.notify();
        run.active
    }

    fn cancel_run(&mut self, captured: u64) {
        if self
            .run
            .as_mut()
            .is_some_and(|run| run.request_cancel(captured, self.job.poll()))
        {
            self.job.cancel();
        }
    }

    fn watch_picker(query: &Entity<InputState>, cx: &mut Context<Self>) -> Subscription {
        cx.subscribe(query, |view, entity, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change)
                && view
                    .picker
                    .as_ref()
                    .is_some_and(|picker| picker.query.entity_id() == entity.entity_id())
            {
                if let Some(picker) = &mut view.picker {
                    picker.selected = None;
                    picker.navigation_focus = None;
                }
                view.revision = view.revision.wrapping_add(1);
                cx.notify();
            }
        })
    }

    fn open_picker(&mut self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let query = Editor::field("", 256, window, cx);
        let subscription = Self::watch_picker(&query, cx);
        let (snapshot, error) = match folders::saved_folders_snapshot(path) {
            Ok(snapshot) => (Some(snapshot), None),
            Err(error) => (None, Some(error.to_string())),
        };
        self.picker = Some(SavedFolderPicker {
            incarnation: self.revision,
            basis: PickerBasis {
                draft: self.editor.draft(cx),
                baseline: self.editor.baseline.as_ref().map(SavedFolderList::id),
                revision: self.draft_revision,
            },
            query: query.clone(),
            _subscription: subscription,
            scroll: gpui_kit::UniformListScrollHandle::new(),
            snapshot,
            selected: None,
            error,
            result_focus: Rc::new(RefCell::new(HashMap::new())),
            navigation_focus: None,
        });
        query.read(cx).focus_handle(cx).focus(window, cx);
    }

    fn retire_picker(&mut self) {
        self.picker = None;
        self.revision = self.revision.wrapping_add(1);
    }

    fn picker_matches(&self, cx: &App) -> Vec<usize> {
        let Some(picker) = &self.picker else {
            return Vec::new();
        };
        let query = picker.query.read(cx).value().to_lowercase();
        picker.snapshot.as_ref().map_or_else(Vec::new, |snapshot| {
            snapshot
                .entries()
                .iter()
                .enumerate()
                .filter(|(_, entry)| folder_matches(entry, &query))
                .map(|(index, _)| index)
                .collect()
        })
    }

    fn act(
        &mut self,
        receipt: Receipt,
        intent: Intent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current(receipt, window, cx)
            || self.saving
            || self.loading
            || self.starting
            || window.has_active_dialog(cx)
            || (self.picker.is_some()
                && !matches!(
                    intent,
                    Intent::RefreshPicker(_)
                        | Intent::ClosePicker(_)
                        | Intent::PickFolder(..)
                        | Intent::MovePicker(..)
                ))
            || (matches!(
                intent,
                Intent::Save | Intent::ConfirmDelete(_) | Intent::Reorder(..) | Intent::Run(_)
            ) && !self.can_start_save(window, cx))
        {
            return;
        }
        self.revision = self.revision.wrapping_add(1);
        match intent {
            Intent::OpenPicker
                if self.picker.is_none()
                    && self.editor.folders.len() < 32
                    && self.editor.decision.0.is_none() =>
            {
                self.open_picker(folders::FOLDERS_FILE, window, cx);
                cx.notify();
                return;
            }
            Intent::ClosePicker(id)
                if picker_current(self.picker.as_ref().map(|p| p.incarnation), id) =>
            {
                self.picker = None;
                self.focus.focus(window, cx);
                cx.notify();
                return;
            }
            Intent::RefreshPicker(id)
                if picker_current(self.picker.as_ref().map(|p| p.incarnation), id) =>
            {
                let draft = self.editor.draft(cx);
                let baseline = self.editor.baseline.as_ref().map(SavedFolderList::id);
                let picker = self.picker.as_mut().unwrap();
                picker.incarnation = self.revision;
                picker.basis = PickerBasis {
                    draft,
                    baseline,
                    revision: self.draft_revision,
                };
                picker.selected = None;
                picker.navigation_focus = None;
                picker.result_focus.borrow_mut().clear();
                match folders::saved_folders_snapshot(folders::FOLDERS_FILE) {
                    Ok(snapshot) => {
                        picker.snapshot = Some(snapshot);
                        picker.error = None;
                    }
                    Err(error) => {
                        picker.snapshot = None;
                        picker.error = Some(error.to_string());
                    }
                }
                cx.notify();
                return;
            }
            Intent::MovePicker(id, delta)
                if picker_current(self.picker.as_ref().map(|p| p.incarnation), id) =>
            {
                let matches = self.picker_matches(cx);
                let picker = self.picker.as_mut().unwrap();
                picker.selected = picker_position(&matches, picker.selected, delta);
                if let Some(position) = picker
                    .selected
                    .and_then(|index| matches.iter().position(|value| *value == index))
                {
                    picker
                        .scroll
                        .scroll_to_item(position, gpui_kit::ScrollStrategy::Nearest);
                }
                cx.notify();
                return;
            }
            Intent::PickFolder(id, index)
                if picker_current(self.picker.as_ref().map(|p| p.incarnation), id) =>
            {
                let picker = self.picker.as_ref().unwrap();
                let mut draft = self.editor.draft(cx);
                let result = if !self.picker_matches(cx).contains(&index) {
                    Err("Saved folder is unavailable".into())
                } else {
                    picker
                        .snapshot
                        .as_ref()
                        .ok_or_else(|| "Saved folders are unavailable".to_owned())
                        .and_then(|snapshot| {
                            picker.basis.append(
                                &mut draft,
                                self.editor.baseline.as_ref().map(SavedFolderList::id),
                                self.draft_revision,
                                folders::FOLDERS_FILE,
                                snapshot,
                                index,
                            )
                        })
                };
                match result {
                    Ok(()) => {
                        let field = Editor::field(
                            draft.folders.last().map_or("", String::as_str),
                            32767,
                            window,
                            cx,
                        );
                        self.editor.subscriptions.push(Editor::watch(&field, cx));
                        self.editor.folders.push(field);
                        self.picker = None;
                        self.focus.focus(window, cx);
                    }
                    Err(error) => self.picker.as_mut().unwrap().error = Some(error),
                }
                cx.notify();
                return;
            }
            _ => {}
        }
        let editor = &mut self.editor;
        match intent {
            Intent::Save => {
                self.focus.focus(window, cx);
                self.save(window, cx);
            }
            Intent::Cancel => {
                editor.decision.cancel();
                self.focus.focus(window, cx);
            }
            Intent::Discard => {
                if let Some(next) = editor.decision.0.take() {
                    if let Replacement::Delete(id) = next {
                        self.replace(Replacement::Select(id), window, cx);
                        self.editor.decision.0 = Some(next);
                    } else {
                        self.replace(next, window, cx);
                    }
                    self.focus.focus(window, cx);
                }
            }
            Intent::ConfirmDelete(id)
                if !editor.dirty(cx)
                    && matches!(editor.decision.0, Some(Replacement::Delete(current)) if current == id) =>
            {
                if let Some(basis) = editor.baseline.clone().filter(|list| list.id() == id) {
                    self.mutate_lists(ListMutation::Delete(basis), window, cx);
                }
            }
            _ if editor.decision.0.is_some() => {}
            Intent::Replace(next) => {
                if !matches!(next, Replacement::Select(id) if editor.baseline.as_ref().is_some_and(|l| l.id() == id))
                {
                    self.focus.focus(window, cx);
                    let dirty = editor.dirty(cx);
                    if let Some(next) = editor.decision.request(next, dirty) {
                        self.replace(next, window, cx);
                    }
                }
            }
            Intent::Add if editor.folders.len() < 32 => {
                let field = Editor::field("", 32767, window, cx);
                editor.subscriptions.push(Editor::watch(&field, cx));
                editor.folders.push(field);
            }
            Intent::Remove(index) if index < editor.folders.len() => {
                editor.folders.remove(index);
                drop(editor.subscriptions.remove(index + 1));
            }
            Intent::Move(from, to) if from < editor.folders.len() && to < editor.folders.len() => {
                editor.folders.swap(from, to);
                editor.subscriptions.swap(from + 1, to + 1);
            }
            Intent::Reload => {
                if editor.dirty(cx) {
                    self.notice = Some("Save or discard your draft before reloading".into());
                } else {
                    self.focus.focus(window, cx);
                    self.load(window, cx);
                }
            }
            Intent::Delete => {
                if let Some(id) = editor.baseline.as_ref().map(SavedFolderList::id) {
                    editor.decision.0 = Some(Replacement::Delete(id));
                    self.focus.focus(window, cx);
                }
            }
            Intent::Reorder(id, index, order, basis) => {
                self.mutate_lists(ListMutation::Reorder(id, index, order, basis), window, cx);
            }
            Intent::Run(id) => {
                self.focus.focus(window, cx);
                self.start_saved(id, window, cx);
            }
            Intent::CancelRun(id) => self.cancel_run(id),
            _ => {}
        }
        cx.notify();
    }

    fn button(
        &self,
        id: impl Into<gpui::ElementId>,
        label: impl Into<SharedString>,
        intent: Intent,
        cx: &mut Context<Self>,
    ) -> Button {
        let receipt = self.receipt();
        Button::new(id)
            .small()
            .label(label)
            .on_click(cx.listener(move |view, _, window, cx| {
                view.act(receipt, intent.clone(), window, cx);
            }))
    }
}

impl HostedUtility for ExplorerTabsView {
    const KIND: utility_mount::UtilityKind = utility_mount::UtilityKind::ExplorerTabs;
    const PANEL: Option<Panel> = None;
    const KEY: &'static str = "explorer-tabs";
    const TITLE: &'static str = "Explorer Tabs";
    const INITIAL: (f32, f32) = (640., 520.);
    const MINIMUM: (f32, f32) = (320., 240.);

    fn workspace(root: &RootWindow) -> Option<Entity<Self>> {
        root.explorer_tabs_view.clone()
    }
    fn popup(root: &RootWindow) -> Option<&utility_mount::UtilityPopup> {
        root.explorer_tabs_host.popup.as_ref()
    }
    fn popup_mut(root: &mut RootWindow) -> &mut Option<utility_mount::UtilityPopup> {
        &mut root.explorer_tabs_host.popup
    }
    fn retiring(root: &mut RootWindow) -> &mut Vec<RetiringHashWindow> {
        &mut root.explorer_tabs_host.retiring
    }
    fn drain(root: &mut RootWindow, cx: &mut Context<RootWindow>, detach: bool) {
        root.drain_host_geometry::<Self>(cx, detach);
    }
    fn reattach(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.reattach_host_geometry::<Self>(cx);
    }
    fn size_error(root: &mut RootWindow, message: Option<String>, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.explorer_tabs_view.clone() {
            view.update(cx, |view, cx| {
                view.presentation_error = message;
                cx.notify();
            });
        }
    }
    fn remember(
        root: &mut RootWindow,
        mode: multi_launcher::settings::RememberedPresentation,
        cx: &mut Context<RootWindow>,
    ) {
        if mode == multi_launcher::settings::RememberedPresentation::Popout {
            root.floating_workspace.unmount(KEY);
        } else {
            root.sync_explorer_tabs_mount(cx);
        }
        root.remember_host_presentation(Self::KEY, mode, cx);
    }
    fn stage_dock(
        root: &mut RootWindow,
        destination: &MountReceipt,
        cx: &mut Context<RootWindow>,
    ) -> bool {
        root.explorer_tabs_view
            .as_ref()
            .is_some_and(|view| destination.matches(&view.read(cx).mount_receipt))
            && root.sync_explorer_tabs_mount(cx).is_some()
    }
    fn rollback_staged_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.floating_workspace.unmount(KEY);
        cx.notify();
    }
    fn recover_to_dock(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        if let Some(view) = root.explorer_tabs_view.as_ref().map(|view| view.read(cx))
            && view.open
            && !view.popout
            && view.mount_receipt.is_current()
        {
            root.floating_workspace
                .mount_preserving_focus(KEY, view.mount);
        }
        cx.notify();
    }
    fn retire(root: &mut RootWindow, cx: &mut Context<RootWindow>) {
        root.explorer_tabs_host.owner.retire();
        if let Some(popup) = root.explorer_tabs_host.popup.take() {
            root.explorer_tabs_host.retiring.push(RetiringHashWindow {
                window: popup.window,
                native_window: popup.native,
            });
        }
        if let Some(view) = &root.explorer_tabs_view {
            view.update(cx, |view, cx| view.shutdown(cx));
        }
        root.floating_workspace.unmount(KEY);
    }
    fn observe(_: &mut RootWindow, _: WindowId, _: &mut Context<RootWindow>) {}
    fn root(&self) -> WeakEntity<RootWindow> {
        self.root.clone()
    }
    fn open(&self) -> bool {
        self.open
    }
    fn rehosting(&self) -> bool {
        self.rehosting
    }
    fn transfer_requires_activation(&self) -> bool {
        true
    }
    fn transfer_source_current(
        &self,
        root: &RootWindow,
        window: &Window,
        cx: &App,
        modal: bool,
    ) -> bool {
        self.transfer_source.as_ref().is_some_and(|source| {
            let TransferSource {
                host,
                gesture,
                popout,
                focus,
                ..
            } = source;
            !modal
                && !window.has_active_prompt()
                && self.rehosting
                && self.open
                && self.mount_receipt.is_current()
                && !self.composing(cx)
                && !self.loading
                && !self.saving
                && !self.starting
                && !self.run.as_ref().is_some_and(|run| run.active)
                && self.editor.decision.0.is_none()
                // The view may already be mounted in the destination. The source
                // remains owned by its captured dock mount or tracked popup.
                && *host == window.window_handle().window_id()
                && focus.is_focused(window)
                && checked_native_window(window).ok().flatten() == Some(gesture.source)
                && current_foreground_identity() == Some(gesture.source.identity)
                && json_utility::native_host_current(
                    &root.root_visibility,
                    gesture.visibility_revision,
                    Some(gesture.source),
                    *popout,
                )
                && !root.restart_admission.is_fenced()
                && if *popout {
                    root.explorer_tabs_host.popup.as_ref().is_some_and(|p| {
                        p.window.window_id() == *host && p.native == Some(gesture.source)
                    })
                } else {
                    root.root_window.is_some_and(|w| w.window_id() == *host)
                        && source.dock_mount_is_current(&root.floating_workspace)
                        && root.floating_workspace.focused_window() == Some(KEY)
                        && !root.root_menu_or_dialog_open(&window.context_stack())
                        && root.external_owner_is_current(Some(focus), window, cx)
                }
        })
    }
    fn transfer_commit_current(&self, root: &RootWindow, _: &App) -> bool {
        self.open
            && self.popout
            && self.rehosting
            && self.mount_receipt.is_current()
            && root
                .explorer_tabs_host
                .popup
                .as_ref()
                .is_some_and(|p| p.window.window_id() == self.host && p.native == self.native)
            && self.native.is_some_and(|n| {
                native_window_is_valid(n) && current_foreground_identity() == Some(n.identity)
            })
    }
    fn editor_rehost_ready(&self, cx: &App) -> bool {
        !self.composing(cx)
            && !self.loading
            && !self.saving
            && !self.starting
            && !self.run.as_ref().is_some_and(|run| run.active)
            && self.editor.decision.0.is_none()
    }
    fn close_blocked(&self, _: &App) -> bool {
        self.saving || self.rehosting
    }
    fn close_observer_current(
        root: &RootWindow,
        id: WindowId,
        native: Option<NativeWindow>,
        cx: &App,
    ) -> bool {
        root.explorer_tabs_view
            .as_ref()
            .is_some_and(|v| v.read(cx).is_mounted_in(id, true))
            && root
                .explorer_tabs_host
                .popup
                .as_ref()
                .is_some_and(|p| p.window.window_id() == id && p.native == native)
    }
    fn popout(&self) -> bool {
        self.popout
    }
    fn fenced(&self) -> bool {
        self.admission.is_fenced() || self.root.upgrade().is_none()
    }
    fn receipt(&self) -> MountReceipt {
        self.mount_receipt.clone()
    }
    fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.is_mounted_in(id, popout)
    }
    fn replace(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.replace_host(host, native, window, cx);
    }
    fn set_popout(&mut self, value: bool) {
        self.popout = value;
    }
    fn set_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value {
            if self
                .transfer_source
                .as_ref()
                .is_some_and(|source| source.host == self.host)
            {
                self.restore_focus = None;
            }
            self.transfer_source = None;
        }
        cx.notify();
    }
    fn set_error(&mut self, value: Option<String>) {
        self.presentation_error = value;
    }
    fn set_geometry_error(&mut self, value: Option<String>) {
        self.presentation_error = value;
    }
    fn after_dock(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_host_focus(window, cx);
    }
    fn after_popout(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.restore_host_focus(window, cx);
    }
    fn focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        ExplorerTabsView::focus(self, window, cx);
    }
    fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.owner.retire();
        self.retire_picker();
        self.loading = false;
        self.starting = false;
        self.remembered_popout_pending = false;
        self.rehosting = false;
        self.transfer_source = None;
        self.restore_focus = None;
        cx.notify();
    }
    fn pinned(_: &RootWindow) -> bool {
        false
    }
}

impl Render for ExplorerTabsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let publisher = self.prepare_jump(cx);
        let jump = self.jump.clone();
        let host_receipt = self.mount_receipt.clone();
        let popout = self.popout;
        macro_rules! finish {
            ($body:expr) => {
                $body.children(publisher).into_any_element()
            };
        }
        macro_rules! jb {
            ($button:expr, $name:expr, $label:expr, $order:expr, $enabled:expr) => {
                jump.button($button, $name, $label, $order as u64, $enabled, cx)
            };
        }
        let body = div()
            .id("explorer-tabs-editor")
            .role(Role::Group)
            .aria_label("Explorer Tabs")
            .key_context("ExplorerTabsPane")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_1()
            .size_full()
            .min_h(px(0.))
            .min_w(px(0.))
            .p_2()
            .overflow_y_scroll()
            .track_scroll(&self.body_scroll)
            .child(
                jump.presentation(
                    Button::new("explorer-tabs-presentation")
                        .small()
                        .label(if popout { "Dock" } else { "Pop Out" })
                        .disabled(!self.transfer_ready(cx))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            view.request_rehost(&host_receipt, popout, window, cx)
                        })),
                    self.popout_focus.clone(),
                    self.transfer_ready(cx),
                    cx,
                ),
            )
            .when_some(self.presentation_error.clone(), |body, error| {
                body.child(Label::new(error))
            });
        if self.loading || self.saving || self.starting {
            return finish!(body.child(Label::new(if self.loading {
                "Loading folder lists…"
            } else if self.starting {
                "Preparing saved folder list…"
            } else {
                "Saving folder list…"
            })));
        }
        let body = body.when_some(self.notice.clone(), |body, message| {
            body.child(Label::new(message))
        });
        let body = if let Some(run) = &self.run {
            let status = if run.cancelling {
                "Stopping".to_owned()
            } else if run.active {
                "Opening folders".to_owned()
            } else if run.failed {
                "Worker stopped without a report; Explorer effects are unknown".to_owned()
            } else {
                run.report.as_ref().map_or_else(
                    || "No report".to_owned(),
                    |report| outcome_label(report.operation.outcome()).to_owned(),
                )
            };
            let mut body = body.child(Label::new(format!("{} — {status}", run.snapshot.name())));
            if let Some(report) = &run.report {
                for tab in report.operation.verified_prefix() {
                    body = body.child(Label::new(format!(
                        "Verified tab {}: {}",
                        tab.ordinal(),
                        tab.folder().as_str()
                    )));
                }
                if let Some(step) = report.operation.attempted_unverified() {
                    body = body.child(Label::new(format!(
                        "Requested but unverified: {}",
                        step.folder().as_str()
                    )));
                }
                for folder in report.operation.remaining() {
                    body = body.child(Label::new(format!("Not attempted: {}", folder.as_str())));
                }
                if let Some(diagnostic) = &report.diagnostic {
                    body = body.child(Label::new(format!(
                        "{} ({:?})",
                        diagnostic.reason, diagnostic.bootstrap
                    )));
                    if let Some(path) = &diagnostic.owned_resource_path {
                        body = body.child(Label::new(format!(
                            "Owned temporary directory remains: {}",
                            path.display()
                        )));
                    }
                }
            }
            body
        } else {
            body
        };
        if let Some(picker) = &self.picker {
            let incarnation = picker.incarnation;
            let receipt = self.receipt();
            let query = picker.query.clone();
            let key_query = query.clone();
            let matches = self.picker_matches(cx);
            let count = matches.len();
            let snapshot = picker.snapshot.clone();
            let selected = picker.selected;
            let owner = cx.weak_entity();
            let row_jump = jump.clone();
            let result_focus = picker.result_focus.clone();
            let rows = gpui_kit::uniform_list(
                "explorer-tabs-saved-folders",
                count,
                move |range, _, app| {
                    range
                        .filter_map(|position| {
                            let index = *matches.get(position)?;
                            let entry = snapshot.as_ref()?.entries().get(index)?;
                            let (visible, label) = picker_result_labels(entry);
                            let owner = owner.clone();
                            let focus = result_focus
                                .borrow_mut()
                                .entry(index)
                                .or_insert_with(|| app.focus_handle())
                                .clone();
                            let button = Button::new(("explorer-tabs-saved-folder", index))
                                .small()
                                .label(visible)
                                .accessibility_label(label.clone())
                                .selected(selected == Some(index))
                                .tooltip(entry.path.clone())
                                .on_click(move |_, window, app| {
                                    let _ = owner.update(app, |view, cx| {
                                        view.act(
                                            receipt,
                                            Intent::PickFolder(incarnation, index),
                                            window,
                                            cx,
                                        )
                                    });
                                });
                            Some(row_jump.result(
                                button,
                                index,
                                &label,
                                3 + position as u64,
                                focus,
                                app,
                            ))
                        })
                        .collect::<Vec<_>>()
                },
            )
            .track_scroll(&picker.scroll)
            .w_full()
            .h(px(PICKER_ROW_HEIGHT * count.min(6) as f32))
            .flex_shrink_0();
            return finish!(
                body.capture_key_down(cx.listener(
                    move |view, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.modifiers != Modifiers::default() {
                            return;
                        }
                        let focused = view
                            .picker
                            .as_ref()
                            .filter(|p| p.incarnation == incarnation)
                            .and_then(|p| {
                                p.result_focus.borrow().iter().find_map(|(index, focus)| {
                                    focus.is_focused(window).then_some(*index)
                                })
                            });
                        let Some(key) = picker_result_key(
                            event.keystroke.key.as_str(),
                            event.is_held,
                            focused,
                            &view.picker_matches(cx),
                        ) else {
                            return;
                        };
                        let Some(focused) = focused else {
                            return;
                        };
                        if let Some(picker) = view.picker.as_mut() {
                            if picker.navigation_focus != Some(focused) {
                                picker.navigation_focus = Some(focused);
                                picker.selected = Some(focused);
                            }
                        }
                        let intent = match key {
                            PickerKey::Move(delta) => Some(Intent::MovePicker(incarnation, delta)),
                            PickerKey::Choose => view
                                .picker
                                .as_ref()
                                .and_then(|p| p.selected)
                                .map(|index| Intent::PickFolder(incarnation, index)),
                        };
                        if let Some(intent) = intent {
                            window.prevent_default();
                            cx.stop_propagation();
                            view.act(receipt, intent, window, cx);
                        }
                    }
                ))
                .child(Label::new("Saved folders"))
                .child(Label::new("Search label, alias or path"))
                .child(jump.field(
                    Input::new(&query).aria_label("Search saved folders by label, alias or path"),
                    "picker-query",
                    "Search saved folders",
                    0,
                    key_query.read(cx).focus_handle(cx),
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(jb!(
                            self.button(
                                "refresh-saved-folders",
                                "Refresh",
                                Intent::RefreshPicker(incarnation),
                                cx,
                            ),
                            "picker-refresh",
                            "Refresh",
                            1,
                            true
                        ))
                        .child(jb!(
                            self.button(
                                "cancel-saved-folders",
                                "Cancel",
                                Intent::ClosePicker(incarnation),
                                cx,
                            ),
                            "picker-cancel",
                            "Cancel",
                            2,
                            true
                        )),
                )
                .when_some(picker.error.clone(), |body, error| {
                    body.child(Label::new(error))
                })
                .when(count == 0 && picker.snapshot.is_some(), |body| {
                    body.child(Label::new("No matching saved folders"))
                })
                .child(rows)
            );
        }
        if let Some(Replacement::Delete(id)) = self.editor.decision.0
            && !self.editor.dirty(cx)
        {
            return finish!(
                body.child(Label::new("Delete this saved folder list?"))
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(jb!(
                                self.button(
                                    "confirm-delete-list",
                                    "Delete list",
                                    Intent::ConfirmDelete(id),
                                    cx,
                                ),
                                "confirm-delete",
                                "Delete list",
                                0,
                                true
                            ))
                            .child(jb!(
                                self.button("cancel-delete-list", "Cancel", Intent::Cancel, cx),
                                "cancel-delete",
                                "Cancel",
                                1,
                                true
                            )),
                    )
            );
        }
        if self.editor.decision.0.is_some() {
            return finish!(
                body.child(Label::new("Save changes before switching or deleting?"))
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .child(jb!(
                                self.button("decision-save", "Save", Intent::Save, cx),
                                "decision-save",
                                "Save",
                                0,
                                true
                            ))
                            .child(jb!(
                                self.button("decision-discard", "Discard", Intent::Discard, cx),
                                "decision-discard",
                                "Discard",
                                1,
                                true
                            ))
                            .child(jb!(
                                self.button("decision-cancel", "Cancel", Intent::Cancel, cx),
                                "decision-cancel",
                                "Cancel",
                                2,
                                true
                            )),
                    )
            );
        }
        let list_count = self.store.as_ref().map_or(0, |store| store.lists().len());
        let name_order = 1 + list_count * 3;
        let folder_order = name_order + 1;
        let action_order = folder_order + self.editor.folders.len() * 4;
        let mut lists = div().flex().flex_wrap().flex_shrink_0().gap_1().child(jb!(
            self.button("new-list", "New", Intent::Replace(Replacement::New), cx),
            "new-list",
            "New",
            0,
            true
        ));
        if let Some(store) = &self.store {
            for (index, list) in store.lists().iter().enumerate() {
                let id = list.id();
                lists = lists.child(
                    div()
                        .id(("saved-list-row", id.get() as usize))
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(
                            jump.selectable(
                                self.button(
                                    ("explorer-tabs-list", id.get() as usize),
                                    list.name().to_owned(),
                                    Intent::Replace(Replacement::Select(id)),
                                    cx,
                                )
                                .ghost()
                                .selected(
                                    self.editor
                                        .baseline
                                        .as_ref()
                                        .is_some_and(|saved| saved.id() == id),
                                ),
                                format!("list/{}", id.get()),
                                list.name(),
                                1 + index as u64 * 3,
                                cx,
                            ),
                        )
                        .child(jb!(
                            self.button(
                                "list-up",
                                "↑",
                                Intent::Reorder(
                                    id,
                                    index.saturating_sub(1),
                                    store.lists().iter().map(SavedFolderList::id).collect(),
                                    list.clone(),
                                ),
                                cx,
                            )
                            .accessibility_label(format!("Move {} up", list.name()))
                            .disabled(index == 0),
                            format!("list/{}/up", id.get()),
                            "Move list up",
                            2 + index * 3,
                            index > 0
                        ))
                        .child(jb!(
                            self.button(
                                "list-down",
                                "↓",
                                Intent::Reorder(
                                    id,
                                    index + 1,
                                    store.lists().iter().map(SavedFolderList::id).collect(),
                                    list.clone(),
                                ),
                                cx,
                            )
                            .accessibility_label(format!("Move {} down", list.name()))
                            .disabled(index + 1 == store.lists().len()),
                            format!("list/{}/down", id.get()),
                            "Move list down",
                            3 + index * 3,
                            index + 1 < store.lists().len()
                        )),
                );
            }
        }
        let mut body = body.child(lists).child(Label::new("List name")).child(
            div().max_w(px(280.)).flex_shrink_0().child(jump.field(
                Input::new(&self.editor.name).aria_label("List name"),
                "name",
                "List name",
                name_order as u64,
                self.editor.name.read(cx).focus_handle(cx),
                cx,
            )),
        );
        for (index, field) in self.editor.folders.iter().enumerate() {
            body = body.child(
                div()
                    .id(gpui::ElementId::View(field.entity_id()))
                    .flex()
                    .flex_shrink_0()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.))
                            .max_w(px(280.))
                            .child(jump.field(
                                Input::new(field).aria_label(format!("Folder {}", index + 1)),
                                &format!("folder/{index}"),
                                "Folder path",
                                (folder_order + index * 4) as u64,
                                field.read(cx).focus_handle(cx),
                                cx,
                            )),
                    )
                    .child(jb!(
                        self.button("remove-folder", "Remove", Intent::Remove(index), cx)
                            .accessibility_label(format!("Remove folder {}", index + 1)),
                        format!("folder/{index}/remove"),
                        "Remove folder",
                        folder_order + index * 4 + 1,
                        true
                    ))
                    .child(jb!(
                        self.button(
                            "folder-up",
                            "↑",
                            Intent::Move(index, index.saturating_sub(1)),
                            cx,
                        )
                        .accessibility_label(format!("Move folder {} up", index + 1))
                        .disabled(index == 0),
                        format!("folder/{index}/up"),
                        "Move folder up",
                        folder_order + index * 4 + 2,
                        index > 0
                    ))
                    .child(jb!(
                        self.button("folder-down", "↓", Intent::Move(index, index + 1), cx)
                            .accessibility_label(format!("Move folder {} down", index + 1))
                            .disabled(index + 1 == self.editor.folders.len()),
                        format!("folder/{index}/down"),
                        "Move folder down",
                        folder_order + index * 4 + 3,
                        index + 1 < self.editor.folders.len()
                    )),
            );
        }
        finish!(
            body.child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .gap_1()
                    .child(jb!(
                        self.button("add-folder", "Add folder", Intent::Add, cx)
                            .disabled(self.editor.folders.len() >= 32),
                        "add-folder",
                        "Add folder",
                        action_order,
                        self.editor.folders.len() < 32
                    ),)
                    .child(jb!(
                        self.button(
                            "add-saved-folder",
                            "Add saved folder",
                            Intent::OpenPicker,
                            cx,
                        )
                        .disabled(self.editor.folders.len() >= 32),
                        "add-saved-folder",
                        "Add saved folder",
                        action_order + 1,
                        self.editor.folders.len() < 32
                    ),),
            )
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .flex_wrap()
                    .gap_1()
                    .child(jb!(
                        self.button("save-list", "Save list", Intent::Save, cx),
                        "save-list",
                        "Save list",
                        action_order + 2,
                        true
                    ))
                    .child(jb!(
                        self.button("delete-list", "Delete list", Intent::Delete, cx)
                            .disabled(self.editor.baseline.is_none()),
                        "delete-list",
                        "Delete list",
                        action_order + 3,
                        self.editor.baseline.is_some()
                    ),)
                    .when_some(
                        self.editor.baseline.as_ref().map(SavedFolderList::id),
                        |row, id| {
                            row.child(jb!(
                                self.button("run-list", "Run saved list", Intent::Run(id), cx)
                                    .disabled(
                                        self.editor.dirty(cx)
                                            || self.run.as_ref().is_some_and(|run| run.active),
                                    ),
                                "run-list",
                                "Run saved list",
                                action_order + 4,
                                !self.editor.dirty(cx)
                                    && !self.run.as_ref().is_some_and(|run| run.active)
                            ))
                        },
                    )
                    .when_some(
                        self.run.as_ref().filter(|run| run.active).map(|run| run.id),
                        |row, id| {
                            row.child(jb!(
                                self.button("cancel-run", "Cancel run", Intent::CancelRun(id), cx)
                                    .disabled(self.run.as_ref().is_some_and(|run| run.cancelling)),
                                "cancel-run",
                                "Cancel run",
                                action_order + 5,
                                !self.run.as_ref().is_some_and(|run| run.cancelling)
                            ))
                        },
                    )
                    .child(jb!(
                        self.button("reload-storage", "Reload storage", Intent::Reload, cx),
                        "reload-storage",
                        "Reload storage",
                        action_order + 6,
                        true
                    )),
            )
        )
    }
}

impl RootWindow {
    pub(super) fn sync_explorer_tabs_mount(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<MountIdentity> {
        let view = self.explorer_tabs_view.as_ref()?.read(cx);
        if !view.open || view.popout || !view.mount_receipt.is_current() {
            return None;
        }
        let mount = view.mount;
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount(KEY, mount);
            self.seed_attached_utility_size(KEY, cx);
        }
        Some(mount)
    }

    pub(super) fn explorer_tabs_blocks_root_close(&self, cx: &App) -> bool {
        self.explorer_tabs_host.blocks_close()
            || self.explorer_tabs_view.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                view.saving || view.rehosting
            })
    }

    #[inline(never)]
    pub(super) fn open_explorer_tabs_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
        {
            return;
        }
        if self.explorer_tabs_host.popup.is_some() {
            self.reveal_hosted_popup_if::<ExplorerTabsView>(
                window,
                cx,
                |_, _| true,
                |view, window, cx| view.focus(window, cx),
            );
            return;
        }
        if self.explorer_tabs_host.blocks_close() {
            return;
        }
        let fresh = self
            .explorer_tabs_view
            .as_ref()
            .is_none_or(|view| !view.read(cx).open);
        let mount = if let Some(view) = self.explorer_tabs_view.clone() {
            view.update(cx, |view, cx| {
                if !view.open {
                    view.replace_host(
                        window.window_handle(),
                        checked_native_window(window).ok().flatten(),
                        window,
                        cx,
                    );
                    view.open = true;
                    view.popout = false;
                    if view.store.is_none() && !view.editor.dirty(cx) {
                        view.load(window, cx);
                    }
                    cx.notify();
                }
                view.mount
            })
        } else {
            let owner = self.explorer_tabs_host.owner.clone();
            let receipt = owner.attach();
            let mount = MountIdentity {
                generation: receipt.generation(),
                session_epoch: receipt.owner_identity(),
            };
            let root = cx.weak_entity();
            let profile = self.app_data_root.clone();
            let admission = self.restart_admission.clone();
            self.explorer_tabs_view = Some(cx.new(|cx| {
                ExplorerTabsView::new(root, admission, profile, mount, owner, receipt, window, cx)
            }));
            mount
        };
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount(KEY, mount);
            self.seed_attached_utility_size(KEY, cx);
        }
        self.raise_floating_workspace_window(KEY, mount, window, cx);
        if fresh
            && multi_launcher::settings::UtilityToolKey::parse("explorer-tabs")
                .ok()
                .is_some_and(|key| {
                    self.utility_presentations.preference(key)
                        == Some(multi_launcher::settings::RememberedPresentation::Popout)
                })
            && let Some(view) = self.explorer_tabs_view.clone()
        {
            if view.read(cx).loading {
                view.update(cx, |view, _| view.remembered_popout_pending = true);
            } else {
                let weak = view.downgrade();
                let receipt = view.read(cx).mount_receipt.clone();
                window.defer(cx, move |window, app| {
                    let _ = weak.update(app, |view, cx| {
                        view.request_rehost(&receipt, false, window, cx)
                    });
                });
            }
        }
        cx.notify();
    }

    fn close_explorer_tabs_view(
        &mut self,
        mount: MountIdentity,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.floating_workspace_mount_is_current(KEY, mount, cx) {
            return;
        }
        if let Some(view) = &self.explorer_tabs_view {
            if view.read(cx).saving || view.read(cx).rehosting {
                return;
            }
            view.update(cx, |view, cx| {
                view.shutdown(cx);
            });
        }
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
    }

    pub(super) fn handle_explorer_tabs_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(owner) = self.explorer_tabs_view.clone() else {
            return false;
        };
        if window.has_active_prompt() || window.has_active_dialog(cx) {
            return false;
        }
        let view = owner.read(cx);
        let mount = view.mount;
        if !view.owns_focus(window, cx)
            || !view.host_current_in_root(self, window)
            || !window.is_window_active()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        // GPUI still dispatches key-down capture after a stopped native interceptor.
        // Both routes must consume the same press before changing the decision.
        window.prevent_default();
        match view.editor.decision.escape(
            &mut self.pane_escape_latched,
            held,
            view.saving || view.rehosting,
        ) {
            EscapeAction::CancelDecision => {
                owner.update(cx, |view, cx| {
                    view.editor.decision.cancel();
                    view.revision = view.revision.wrapping_add(1);
                    view.focus.focus(window, cx);
                    cx.notify();
                });
            }
            EscapeAction::Close if view.picker.is_some() => {
                owner.update(cx, |view, cx| {
                    view.picker = None;
                    view.revision = view.revision.wrapping_add(1);
                    view.focus.focus(window, cx);
                    cx.notify();
                });
            }
            EscapeAction::Close if view.popout => {
                self.drain_host_geometry::<ExplorerTabsView>(cx, false);
                window.remove_window();
            }
            EscapeAction::Close => self.close_explorer_tabs_view(mount, window, cx),
            EscapeAction::Consume => {}
        }
        true
    }
}

pub(super) fn render_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.explorer_tabs_view.as_ref()?.read(cx);
    if !view.open || view.popout || !view.mount_receipt.is_current() {
        return None;
    }
    let mount = view.mount;
    Some(
        AttachedFrame {
            root: cx.weak_entity(),
            mount,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    mount: MountIdentity,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for AttachedFrame {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .update(app, |root, cx| {
                if root.floating_workspace_mount_is_current(KEY, self.mount, cx) {
                    build_frame(root, self.mount, cx, self.metrics, self.palette)
                } else {
                    None
                }
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

#[inline(never)]
fn build_frame(
    root: &mut RootWindow,
    mount: MountIdentity,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.explorer_tabs_view.clone()?;
    let resize_focus = view.read(cx).resize_focus.clone();
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let workspace = &mut root.floating_workspace;
    let fitted = workspace.fitted_rect(KEY, DEFAULT_SIZE, available)?;
    let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
    let resize = workspace.reserve_capture(KEY, mount, PointerKind::Resize)?;
    let title_drag = div()
        .id("explorer-tabs-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .items_center()
        .justify_center()
        .child(Label::new("Explorer Tabs").text_size(px(metrics.heading_text_size)));
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(36.0))
        .items_center()
        .px_2()
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("explorer-tabs-close")
                .label("×")
                .accessibility_label("Close Explorer Tabs")
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    root.close_explorer_tabs_view(mount, window, cx)
                })),
        );
    let grip = div()
        .id("explorer-tabs-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize Explorer Tabs")
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("ExplorerTabsPane")
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    KEY,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }))
        .child(Label::new("↘"));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view)
        .child(floating_workspace::pointer_region(grip, resize, fitted, cx));
    Some(
        floating_workspace::floating_frame(
            "explorer-tabs-floating-frame".into(),
            "Explorer Tabs",
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    KEY,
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
        Decision, Draft, EscapeAction, HashWork, ListMutation, MountIdentity, Receipt, Replacement,
        RestartAdmission, Run, RunDriver, launch_rejection, provider_is_current, search_providers,
    };
    use multi_launcher::{
        explorer_tabs::{
            ExplorerTabsJobState, ExplorerTabsStartError, FolderListStore, FolderTabRequest,
        },
        platform::app_data::AppDataRoot,
    };
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;

    #[::core::prelude::v1::test]
    fn picker_caps_visible_characters_but_keeps_full_identity_and_search() {
        use super::{FolderEntry, folder_matches, picker_result_labels};

        let label = "🍎".repeat(64);
        let alias = "é".repeat(32);
        let path = "路".repeat(80);
        let entry = FolderEntry {
            label: format!("{label}name"),
            alias: Some(format!("{alias}other")),
            path: format!("{path}suffix"),
        };
        let (visible, full) = picker_result_labels(&entry);
        assert_eq!(visible, format!("{label} ({alias}) — {path}"));
        assert_eq!(full, format!("{label}name ({alias}other) — {path}suffix"));
        for term in ["name", "other", "suffix"] {
            assert!(folder_matches(&entry, term));
        }
        let plain = FolderEntry {
            label: "Home".into(),
            alias: None,
            path: r"C:\Home".into(),
        };
        let (visible, full) = picker_result_labels(&plain);
        assert_eq!(visible, r"Home — C:\Home");
        assert_eq!(visible, full);
    }

    #[::core::prelude::v1::test]
    fn transfer_source_tracks_the_captured_dock_mount() {
        use super::*;

        struct EmptyView;
        impl Render for EmptyView {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
            }
        }

        let mut app = gpui_test::TestAppContext::single();
        let host = app.open_window(size(px(400.), px(300.)), |_, _| EmptyView);
        let focus = host.update(&mut app, |_, _, cx| cx.focus_handle()).unwrap();
        let mount = MountIdentity {
            generation: 1,
            session_epoch: 1,
        };
        let replacement = MountIdentity {
            generation: 2,
            session_epoch: 1,
        };
        let source = TransferSource {
            host: host.window_id(),
            gesture: hash_dock::Gesture {
                source: NativeWindow {
                    identity: ForegroundIdentity {
                        hwnd: 1,
                        process_id: 1,
                        thread_id: 1,
                    },
                },
                foreground_authorized: true,
                visibility_revision: 1,
            },
            popout: false,
            mount,
            focus,
        };
        let mut workspace = floating_workspace::FloatingWorkspace::default();
        workspace.mount(KEY, mount);
        assert!(source.dock_mount_is_current(&workspace));
        workspace.mount_preserving_focus(KEY, replacement);
        assert!(!source.dock_mount_is_current(&workspace));
    }

    #[::core::prelude::v1::test]
    fn picker_navigation_requires_a_current_result_focus() {
        use super::{PickerKey, picker_position, picker_result_key};

        let matches = [1, 4, 7];
        assert_eq!(picker_result_key("down", false, None, &matches), None);
        assert_eq!(picker_result_key("enter", false, Some(2), &matches), None);
        assert_eq!(picker_result_key("left", false, Some(4), &matches), None);
        assert_eq!(
            picker_result_key("down", true, Some(4), &matches),
            Some(PickerKey::Move(1))
        );
        assert_eq!(
            picker_result_key("pageup", false, Some(4), &matches),
            Some(PickerKey::Move(-8))
        );
        assert_eq!(picker_result_key("enter", true, Some(4), &matches), None);
        assert_eq!(
            picker_result_key("enter", false, Some(4), &matches),
            Some(PickerKey::Choose)
        );
        assert_eq!(picker_position(&matches, Some(4), 1), Some(7));
        assert_eq!(picker_position(&matches, Some(4), -8), Some(1));
    }

    #[test]
    fn explorer_tabs_hosted_close_retires_picker_and_preserves_draft() {
        use super::*;
        let temp = tempfile::tempdir().unwrap();
        let catalog = temp.path().join("folders.json");
        std::fs::write(&catalog, "[]").unwrap();
        let profile = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| {
            appearance::apply_saved_theme(
                &Default::default(),
                multi_launcher::gui::theme::SystemAppearance::Dark,
                cx,
            );
        });
        let mount = MountIdentity {
            generation: 1,
            session_epoch: 1,
        };
        let owner = MountOwner::default();
        let mount_receipt = owner.attach();
        let handle = app.open_window(size(px(800.), px(650.)), |window, cx| ExplorerTabsView {
            open: true,
            mount,
            resize_focus: cx.focus_handle(),
            focus: cx.focus_handle(),
            popout_focus: cx.focus_handle(),
            owner,
            mount_receipt,
            host: window.window_handle().window_id(),
            native: None,
            popout: false,
            rehosting: false,
            transfer_source: None,
            restore_focus: None,
            remembered_popout_pending: false,
            presentation_error: None,
            root: WeakEntity::new_invalid(),
            admission: Arc::new(RestartAdmission::default()),
            profile,
            store: None,
            editor: Editor::new(None, window, cx),
            picker: None,
            notice: None,
            revision: 0,
            draft_revision: 0,
            loading: false,
            saving: false,
            starting: false,
            job: Box::new(ExplorerTabsJob::default()),
            run: None,
            jump: jump::Paint::default(),
            body_scroll: ScrollHandle::new(),
        });
        handle
            .update(&mut app, |view, window, cx| {
                view.rehosting = true;
                let receipt = view.mount_receipt.clone();
                let foreign = MountOwner::default().attach();
                assert!(!view.focus_dock_anchor(&foreign, window, cx));
                assert!(view.focus_dock_anchor(&receipt, window, cx));
                view.rehosting = false;
                view.editor.name = Editor::field("Unsaved", 128, window, cx);
                view.editor
                    .folders
                    .push(Editor::field(r"C:\existing", 32767, window, cx));
                let draft = view.editor.draft(cx);
                view.open_picker(catalog.to_str().unwrap(), window, cx);
                let receipt = view.receipt();
                let picker_id = view.picker.as_ref().unwrap().incarnation;
                view.retire_picker();
                view.open = false;
                view.mount = MountIdentity {
                    generation: 2,
                    session_epoch: 2,
                };
                view.open = true;
                assert!(view.picker.is_none());
                assert!(!picker_current(
                    view.picker.as_ref().map(|p| p.incarnation),
                    picker_id
                ));
                assert!(!receipt.accepts(view.open, view.receipt()));
                assert_eq!(view.editor.draft(cx), draft);
                assert!(view.editor.dirty(cx));
            })
            .unwrap();
    }

    #[test]
    fn saved_folder_picker_preserves_draft_and_rejects_stale_or_ambiguous_records() {
        use super::{
            PickerBasis, checked_picker_folder, folder_matches, folders, picker_current,
            picker_position,
        };
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("folders.json");
        let path = path.to_str().unwrap();
        let entries = vec![
            folders::FolderEntry {
                label: "Same".into(),
                alias: Some("Work".into()),
                path: r"C:\first".into(),
            },
            folders::FolderEntry {
                label: "Same".into(),
                alias: None,
                path: r"C:\second".into(),
            },
        ];
        std::fs::write(path, serde_json::to_vec(&entries).unwrap()).unwrap();
        let snapshot = folders::saved_folders_snapshot(path).unwrap();
        assert!(folder_matches(&entries[0], "work"));
        assert!(folder_matches(&entries[1], "second"));
        assert!(!folder_matches(&entries[1], "work"));
        assert_eq!(picker_position(&[1, 4, 7], Some(1), 1), Some(4));
        assert_eq!(picker_position(&[1, 4, 7], None, -1), Some(7));
        assert!(!picker_current(None, 5));
        assert!(!picker_current(Some(6), 5));
        assert!(picker_current(Some(6), 6));
        let mut draft = Draft {
            name: "Unsaved".into(),
            folders: vec![r"C:\existing".into()],
        };
        let basis = PickerBasis {
            draft: draft.clone(),
            baseline: None,
            revision: 4,
        };
        assert!(
            basis
                .append(&mut draft, None, 5, path, &snapshot, 1)
                .is_err()
        );
        assert_eq!(draft.folders, vec![r"C:\existing"]);
        basis
            .append(&mut draft, None, 4, path, &snapshot, 1)
            .unwrap();
        assert_eq!(draft.name, "Unsaved");
        assert_eq!(draft.folders, vec![r"C:\existing", r"C:\second"]);
        std::fs::write(path, serde_json::to_vec(&entries[..1]).unwrap()).unwrap();
        assert!(checked_picker_folder(path, &snapshot, 0).is_err());
        let duplicates = vec![entries[0].clone(), entries[0].clone()];
        std::fs::write(path, serde_json::to_vec(&duplicates).unwrap()).unwrap();
        let duplicate_snapshot = folders::saved_folders_snapshot(path).unwrap();
        assert!(checked_picker_folder(path, &duplicate_snapshot, 1).is_err());
        assert_eq!(draft.folders.len(), 2);
    }

    struct FixtureDriver {
        running: bool,
        cancelled: std::cell::Cell<bool>,
    }

    impl RunDriver for FixtureDriver {
        fn set_wake(&mut self, _: Arc<dyn Fn() + Send + Sync>) {}
        fn start(&mut self, _: FolderTabRequest) -> Result<u64, ExplorerTabsStartError> {
            self.running = true;
            Ok(42)
        }
        fn poll(&mut self) -> ExplorerTabsJobState<'_> {
            if self.running {
                ExplorerTabsJobState::Running {
                    id: 42,
                    progress: None,
                }
            } else {
                ExplorerTabsJobState::WorkerFailed { id: 42 }
            }
        }
        fn cancel(&self) {
            self.cancelled.set(true);
        }
    }

    #[test]
    fn explorer_tabs_revoked_launch_never_starts_driver() {
        let mut driver = FixtureDriver {
            running: false,
            cancelled: false.into(),
        };
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let mut store = FolderListStore::open(&root).unwrap();
        let id = Draft {
            name: "Saved".into(),
            folders: vec![r"C:\A".into()],
        }
        .save(None, &mut store)
        .unwrap();
        let snapshot = store.launch_snapshot(id).unwrap();
        for (draft, foreground, modal) in [
            (true, false, false),
            (true, true, true),
            (false, true, false),
        ] {
            if launch_rejection(draft, foreground, modal).is_none() {
                driver.start(snapshot.request().clone()).unwrap();
            }
        }
        assert!(!driver.running);
        if launch_rejection(true, true, false).is_none() {
            driver.start(snapshot.request().clone()).unwrap();
        }
        assert!(driver.running);
    }

    #[test]
    fn explorer_tabs_checked_reorder_delete_and_external_changes() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let mut store = FolderListStore::open(&root).unwrap();
        let draft = Draft {
            name: "First".into(),
            folders: vec![r"C:\A".into()],
        };
        let first = draft.save(None, &mut store).unwrap();
        let second = Draft {
            name: "Second".into(),
            ..draft
        }
        .save(None, &mut store)
        .unwrap();
        let basis = store.lists()[0].clone();
        let order = vec![first, second];
        let reorder = ListMutation::Reorder(first, 1, order.clone(), basis.clone());
        reorder.apply(&mut store).unwrap();
        assert_eq!(
            store
                .lists()
                .iter()
                .map(|list| list.id())
                .collect::<Vec<_>>(),
            [second, first]
        );
        assert!(reorder.apply(&mut store).is_err());
        let mut stale = FolderListStore::open(&root).unwrap();
        store
            .update(first, "Changed", basis.folders().to_vec())
            .unwrap();
        assert!(
            ListMutation::Delete(basis.clone())
                .apply(&mut stale)
                .is_err()
        );
        assert!(ListMutation::Delete(basis).apply(&mut store).is_err());
        let current = store
            .lists()
            .iter()
            .find(|list| list.id() == first)
            .unwrap()
            .clone();
        ListMutation::Delete(current).apply(&mut store).unwrap();
        assert_eq!(store.lists()[0].id(), second);
    }

    #[test]
    fn explorer_tabs_dirty_delete_and_retired_run_receipts() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let mut store = FolderListStore::open(&root).unwrap();
        let draft = Draft {
            name: "Saved".into(),
            folders: vec![r"C:\A".into()],
        };
        let id = draft.save(None, &mut store).unwrap();
        let mut decision = Decision::default();
        let mut edited = draft;
        edited.name = "Edited".into();
        assert_eq!(
            decision.request(
                Replacement::Delete(id),
                edited.dirty(Some(&store.lists()[0]))
            ),
            None
        );
        decision.cancel();
        assert!(edited.dirty(Some(&store.lists()[0])));
        let snapshot = store.launch_snapshot(id).unwrap();
        let mut driver = FixtureDriver {
            running: false,
            cancelled: false.into(),
        };
        let id = driver.start(snapshot.request().clone()).unwrap();
        let admission = Arc::new(RestartAdmission::default());
        let permit = admission.admit().unwrap();
        assert!(admission.begin_confirmation());
        assert!(admission.try_accept(HashWork::Idle).is_err());
        let mut run = Run {
            id,
            snapshot,
            active: true,
            cancelling: false,
            report: None,
            failed: false,
            permit: Some(permit),
        };
        assert!(!run.request_cancel(id + 1, driver.poll()));
        run.observe(ExplorerTabsJobState::WorkerFailed { id: id + 1 });
        assert!(run.active);
        if run.request_cancel(id, driver.poll()) {
            driver.cancel();
        }
        assert!(driver.cancelled.get());
        assert!(run.active && run.cancelling);
        driver.running = false;
        run.observe(driver.poll());
        assert!(!run.active && run.failed && !run.cancelling);
        assert!(admission.try_accept(HashWork::Idle).is_ok());
        assert!(!run.request_cancel(id, driver.poll()));
    }

    #[test]
    fn explorer_tabs_one_escape_cancels_without_closing_on_capture() {
        let mut decision = Decision(Some(Replacement::New));
        let mut latched = false;
        assert_eq!(
            decision.escape(&mut latched, false, false),
            EscapeAction::CancelDecision
        );
        decision.cancel();
        assert_eq!(
            decision.escape(&mut latched, false, false),
            EscapeAction::Consume
        );
        assert_eq!(
            decision.escape(&mut latched, true, false),
            EscapeAction::Consume
        );
        latched = false;
        assert_eq!(
            decision.escape(&mut latched, false, false),
            EscapeAction::Close
        );
    }

    #[test]
    fn explorer_tabs_admits_only_the_exact_enabled_manager() {
        let enabled = HashSet::from(["explorer_tabs".to_owned()]);
        let installed =
            search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let query = " ExPLorerTabs ";
        let rows =
            search_providers::search_routed(installed.plugins(), query, Some(&enabled), None);
        assert_eq!(rows.len(), 1);
        let mut action = rows[0].1.clone();
        assert!(provider_is_current(query, &action, Some(&enabled), None));
        assert!(!provider_is_current(
            "explorertabs extra",
            &action,
            Some(&enabled),
            None
        ));
        assert!(!provider_is_current(
            query,
            &action,
            Some(&HashSet::new()),
            None
        ));
        let caps = HashMap::from([("explorer_tabs".to_owned(), Vec::new())]);
        assert!(!provider_is_current(
            query,
            &action,
            Some(&enabled),
            Some(&caps)
        ));
        action.action = "explorertabs:run:1".into();
        assert!(!provider_is_current(query, &action, Some(&enabled), None));
    }

    #[test]
    fn explorer_tabs_preserves_ordered_duplicates_and_rejects_a_stale_save() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let mut store = FolderListStore::open(&root).unwrap();
        assert!(!store.path().exists());
        let mut draft = Draft {
            name: "Example".into(),
            folders: vec![r"C:\A".into(), r"C:\B".into(), r"C:\A".into()],
        };
        let id = draft.save(None, &mut store).unwrap();
        let baseline = store.lists()[0].clone();
        let mut stale = FolderListStore::open(&root).unwrap();
        draft.folders.swap(0, 1);
        draft.name = "Renamed".into();
        assert_eq!(draft.save(Some(&baseline), &mut store).unwrap(), id);
        let bytes = std::fs::read(store.path()).unwrap();
        assert!(draft.save(Some(&baseline), &mut stale).is_err());
        let reopened = FolderListStore::open(&root).unwrap();
        let saved = &reopened.lists()[0];
        assert_eq!(saved.id(), id);
        assert!(!draft.dirty(Some(saved)));
        assert_eq!(
            saved
                .folders()
                .iter()
                .map(|p| p.as_str())
                .collect::<Vec<_>>(),
            [r"C:\B", r"C:\A", r"C:\A"]
        );
        draft.folders.push("relative".into());
        assert!(draft.save(Some(saved), &mut store).is_err());
        assert_eq!(std::fs::read(store.path()).unwrap(), bytes);
    }

    #[test]
    fn explorer_tabs_dirty_cancel_preserves_draft_and_retires_old_receipts() {
        let draft = Draft {
            name: "scratch".into(),
            folders: vec![r"C:\A".into()],
        };
        let mut decision = Decision::default();
        assert_eq!(decision.request(Replacement::New, draft.dirty(None)), None);
        assert_eq!(decision.0, Some(Replacement::New));
        decision.cancel();
        assert_eq!(decision.0, None);
        assert!(draft.dirty(None));
        let receipt = Receipt {
            mount: MountIdentity {
                generation: 1,
                session_epoch: 1,
            },
            revision: 7,
        };
        assert!(receipt.accepts(true, receipt));
        assert!(!receipt.accepts(false, receipt));
        assert!(!receipt.accepts(
            true,
            Receipt {
                revision: 8,
                ..receipt
            }
        ));
        assert!(!receipt.accepts(
            true,
            Receipt {
                mount: MountIdentity {
                    generation: 2,
                    session_epoch: 2
                },
                ..receipt
            }
        ));
    }
}
