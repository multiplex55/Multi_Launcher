//! Checked Mouse Gesture Query Set receipts for the root presentation owner.
use super::*;
#[cfg(any(test, windows))]
use multi_launcher::commands::ExternalCommand;
use multi_launcher::plugins::mouse_gestures::{GestureRelease, GpuiGestureOwner};

#[cfg(windows)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PriorWindowState {
    Hidden,
    Minimized,
    Visible,
}

#[cfg(windows)]
pub(super) fn prior_window_state(native: NativeWindow) -> Option<PriorWindowState> {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::IsIconic};
    let visible = native_window_is_visible(native).ok()?;
    if !visible {
        Some(PriorWindowState::Hidden)
    } else if unsafe { IsIconic(HWND(native.identity.hwnd as *mut c_void)) }.as_bool() {
        Some(PriorWindowState::Minimized)
    } else {
        Some(PriorWindowState::Visible)
    }
}

#[cfg(windows)]
pub(super) fn rollback_show(native: NativeWindow, prior: PriorWindowState) -> bool {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{SW_HIDE, SW_SHOWMINNOACTIVE, ShowWindow},
    };
    if !native_window_is_valid(native) {
        return false;
    }
    let Some(observed) = prior_window_state(native) else {
        return false;
    };
    if observed == prior {
        return true;
    }
    if observed != PriorWindowState::Visible {
        return false;
    }
    let command = match prior {
        PriorWindowState::Hidden => SW_HIDE,
        PriorWindowState::Minimized => SW_SHOWMINNOACTIVE,
        PriorWindowState::Visible => return true,
    };
    unsafe {
        let _ = ShowWindow(HWND(native.identity.hwnd as *mut c_void), command);
    }
    prior_window_state(native) == Some(prior)
}

fn receipt_current(
    root_matches: bool,
    foreground_matches: bool,
    revision_matches: bool,
    fenced: bool,
    binding_current: bool,
) -> bool {
    root_matches && foreground_matches && revision_matches && !fenced && binding_current
}

pub(super) fn supersedes_pending_gesture(
    pending_gesture: bool,
    incoming_gesture: bool,
    pending_current: bool,
) -> bool {
    pending_gesture && (!incoming_gesture || !pending_current)
}

pub(super) fn committed_return_target(
    previous: Option<ForegroundIdentity>,
    source: ForegroundIdentity,
    root: ForegroundIdentity,
) -> Option<ForegroundIdentity> {
    if source == root {
        previous
    } else {
        Some(source)
    }
}

#[cfg(any(test, windows))]
pub(super) fn owns_native_show(
    owner_active: bool,
    revision_current: bool,
    root_current: bool,
    show_issued: bool,
) -> bool {
    owner_active && revision_current && root_current && show_issued
}

fn query_outcome(action: Action) -> Option<CommandOutcome> {
    let invocation = parse_command(action, None, ActivationSource::Gesture).ok()?;
    match invocation.command {
        Command::Query(command @ QueryCommand::Set { .. }) => {
            Some(handle_query(&command, ActivationSource::Gesture))
        }
        Command::Launcher(multi_launcher::commands::LauncherCommand::Show { query: Some(query) }) => {
            Some(CommandOutcome::query(query))
        }
        _ => None,
    }
}

#[derive(Clone)]
pub(super) struct QueryOutcome {
    pub set: CommandOutcome,
    pub execute: Option<ActivationSource>,
}

fn admitted_query_outcome(action: Action) -> Option<QueryOutcome> {
    let invocation = parse_command(action.clone(), None, ActivationSource::Gesture).ok()?;
    if let Command::Query(command @ QueryCommand::ExecuteFirst { .. }) = invocation.command {
        let mut outcome = handle_query(&command, invocation.source);
        let execute = outcome.activate_first_result.take();
        let query = query_set_outcome_text(&outcome)?;
        if execute != Some(ActivationSource::Gesture) || query.trim().is_empty() {
            return None;
        }
        return Some(QueryOutcome { set: outcome, execute });
    }
    let set = query_outcome(action)?;
    query_set_outcome_text(&set)?;
    Some(QueryOutcome { set, execute: None })
}

#[cfg(any(test, windows))]
enum FirstRoute {
    Utility,
    Clipboard(multi_launcher::clipboard_modify::parser::ClipboardModifyIntent,
        Arc<multi_launcher::clipboard_modify::model::ClipboardModifierCatalog>, String, ProviderSettingsWitness),
    ClipboardUndo(multi_launcher::clipboard_modify::clipboard::UndoWitness,
        Arc<multi_launcher::clipboard_modify::model::ClipboardModifierCatalog>, ProviderSettingsWitness),
    ClipboardOpen(multi_launcher::clipboard_modify::actions::ClipboardModifySectionPayload, ProviderSettingsWitness),
    ClipboardHistoryOpen(ProviderSettingsWitness),
    JsonOpen(multi_launcher::commands::JsonUtilityIntent, ProviderSettingsWitness),
    DiffOpen(multi_launcher::diff::query::DiffOpenPayload, ProviderSettingsWitness),
    RegexOpen(ProviderSettingsWitness),
    XmlOpen(ProviderSettingsWitness),
    MarkdownOpen(ProviderSettingsWitness),
    PasteOpen(ProviderSettingsWitness),
    DiagramOpen(ProviderSettingsWitness),
    MouseSettingsOpen(ProviderSettingsWitness),
    PinboardList(ProviderSettingsWitness),
    PasswordGenerator(ProviderSettingsWitness),
    ConvertPanel(ProviderSettingsWitness),
    CalculationPad(ProviderSettingsWitness),
    QuickNotes(ProviderSettingsWitness),
    NoteReload(ProviderSettingsWitness),
    DateStudio(ProviderSettingsWitness),
    SnippetsOpen(ProviderSettingsWitness),
    SnippetEdit(super::snippets::NamedEditWitness, ProviderSettingsWitness),
    NoteOpen(u64, Arc<multi_launcher::plugins::note::Note>, ProviderSettingsWitness),
    CalendarOpen(super::calendar_view::OpenAuthority, ProviderSettingsWitness),
    TodoOpen(super::todo_view::TodoSearchEntry, ProviderSettingsWitness),
    FileSearch(super::file_search::ScopedReceipt, ProviderSettingsWitness),
    TimerCreate(multi_launcher::commands::TimerCommand, ProviderSettingsWitness),
    TimerGuided(super::timer_view::GuidedOpen, ProviderSettingsWitness),
    TimerMutation(super::timer_search::SearchRow, ProviderSettingsWitness),
    Media(multi_launcher::commands::MediaCommand, ProviderSettingsWitness),
    TaskManager(ProviderSettingsWitness),
    Tempfile(multi_launcher::commands::StorageCommand, ProviderSettingsWitness),
    TempfileOpen(ProviderSettingsWitness),
    Stopwatch(super::stopwatch_search::SearchRow, ProviderSettingsWitness),
    Calculator(super::calculator_search::ScalarResult, ProviderSettingsWitness),
    UnitConvert(String, ProviderSettingsWitness),
    BaseConvert(String, ProviderSettingsWitness),
    TextCase(String, ProviderSettingsWitness),
    DateArithmetic(String, ProviderSettingsWitness),
    Timestamp(String, ProviderSettingsWitness),
    Ip(super::ip_search::Authority, ProviderSettingsWitness),
    Snippet(multi_launcher::plugins::snippets::SnippetEntry,
        multi_launcher::plugins::snippets::SnippetSearchSnapshot,
        Arc<multi_launcher::plugins::snippets::SnippetSearchOwner>, ProviderSettingsWitness),
    Saved(ExternalCommand),
    SavedAssociation(ExternalCommand, external_launch::AssociationKind),
    ProviderAssociation(ExternalCommand, external_launch::AssociationKind, super::search_providers::AssociationAuthority, ProviderSettingsWitness),
    Indexed(ExternalCommand, super::indexed_applications::LaunchAuthority),
    Process(super::process_search::Authority),
    WindowSwitch(super::window_search::SwitchAuthority, ProviderSettingsWitness),
    BrowserSwitch(multi_launcher::plugins::browser_tabs::BrowserTabReceipt, ProviderSettingsWitness),
    DesktopSwitch(super::virtual_desktop_search::Authority, ProviderSettingsWitness),
    Omni {
        source: multi_launcher::plugins::omni_search::OmniSource,
        projection: Arc<super::omni_search::Projection>,
        catalog: Arc<AtomicBool>,
        target: external_launch::OmniTarget,
        command: multi_launcher::commands::ExternalCommand,
    },
    OmniNote {
        version: u64, note: Arc<multi_launcher::plugins::note::Note>,
        projection: Arc<super::omni_search::Projection>,
    },
    OmniCalendar {
        command: multi_launcher::commands::CalendarCommand,
        owner: Arc<multi_launcher::plugins::calendar::CheckedCalendarOwner>,
        snapshot: Arc<multi_launcher::plugins::calendar::CheckedCalendarSnapshot>,
        scope: Arc<AtomicU64>, revision: u64, catalog: Arc<AtomicBool>,
        projection: Arc<super::omni_search::Projection>,
    },
    OmniTodo {
        owner: Arc<multi_launcher::plugins::todo::CheckedTodoOwner>,
        receipt: multi_launcher::plugins::todo::CheckedTodoReceipt,
        scope: Arc<AtomicU64>, revision: u64, catalog: Arc<AtomicBool>,
        projection: Arc<super::omni_search::Projection>,
    },
}

#[derive(Clone)]
pub(super) struct GestureOmniReceipt {
    pub request: Request,
    pub turn: invocation::Turn,
    pub generation: u64,
    pub activation_epoch: u64,
    pub generation_signal: Arc<AtomicU64>,
    pub activation_signal: Arc<AtomicU64>,
    pub provider: Arc<super::omni_search::Provider>,
    pub projection: Arc<super::omni_search::Projection>,
    pub source: multi_launcher::plugins::omni_search::OmniSource,
    pub query: String,
    pub action: Action,
    pub saved: Option<Arc<[Action]>>,
    pub row: LauncherSearchResult,
    pub revision: u64,
}

#[cfg(windows)]
#[derive(Clone)]
pub(super) struct GestureProviderReceipt {
    pub request: Request,
    pub turn: invocation::Turn,
    pub generation: u64,
    pub activation_epoch: u64,
    pub generation_signal: Arc<AtomicU64>,
    pub activation_signal: Arc<AtomicU64>,
    pub authority: super::search_providers::AssociationAuthority,
    settings: ProviderSettingsWitness,
    pub kind: external_launch::AssociationKind,
    pub query: String,
    pub action: Action,
}

#[derive(Clone)]
struct ProviderSettingsWitness { signal: Arc<AtomicU64>, epoch: u64 }

impl ProviderSettingsWitness {
    fn current(&self) -> bool { self.signal.load(Ordering::Acquire) == self.epoch }
}

#[derive(Clone)]
pub(super) struct GestureFileSearchReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    visibility: RootVisibility,
    admission: Arc<RestartAdmission>,
    revision: u64,
    query: String,
    action: Action,
    claimed: Arc<AtomicBool>,
}

impl GestureFileSearchReceipt {
    pub(super) fn current(&self) -> bool {
        #[cfg(windows)]
        { gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current() && !self.admission.is_fenced()
            && self.visibility.is_current(self.revision, true) && !self.visibility.has_current_visibility_request() }
        #[cfg(not(windows))]
        { false }
    }

    pub(super) fn claim(&self) -> bool {
        claim_calendar_open(&self.claimed, self.current())
    }

    pub(super) fn root_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.current() && root.native_window == Some(self.request.root)
            && root.query.read(cx).value().as_str() == self.query
            && root.launcher_results.resolve_result(self.generation, 0, &self.query).is_some_and(|row|
                row.action == self.action && root.gesture_file_search_current(&self.query, &row, self.generation, cx).is_some())
    }
}

#[derive(Clone)]
pub(super) struct GestureNoteReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    version: u64,
}

impl GestureNoteReceipt {
    pub(super) fn matches_note(&self, version: u64, expected: &multi_launcher::plugins::note::Note) -> bool {
        self.version == version && matches!(&self.row.origin,
            LauncherResultOrigin::Note { version: live, note } if *live == version && note.as_ref() == expected)
    }
    pub(super) fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current() && multi_launcher::plugins::note::note_version() == self.version
    }
    pub(super) fn worker_current(&self, visibility: &super::RootVisibility) -> bool {
        #[cfg(windows)]
        { self.identity_current() && visibility.is_current(self.revision, true) && !visibility.has_current_visibility_request() }
        #[cfg(not(windows))]
        { let _ = visibility; false }
    }
    pub(super) fn root_current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
        #[cfg(windows)]
        {
        self.identity_current() && !root.restart_admission.is_fenced() && root.native_window == Some(self.request.root)
            && root.root_visibility.is_current(self.revision, true) && !root.root_visibility.has_current_visibility_request()
            && root.query.read(cx).value().as_str() == self.query
            && root.launcher_results.resolve_result(self.generation, 0, &self.query).as_ref() == Some(&self.row)
            && root.gesture_note_search_current(&self.query, &self.row, self.generation, cx)
                .is_some_and(|(version, _)| version == self.version)
        }
    }
    pub(super) fn presentation_current(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        self.root_current(root, cx) && current_foreground_identity() == Some(self.request.root.identity)
            && native_window_is_valid(self.request.root) && window.is_window_active()
            && !window.has_active_dialog(cx) && !window.has_active_prompt()
            && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
    }
    pub(super) fn revision(&self) -> u64 { self.revision }
}

#[derive(Clone)]
pub(super) struct GestureCalendarOpenReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    authority: super::calendar_view::OpenAuthority,
    claimed: Arc<AtomicBool>,
    cleared: Arc<AtomicBool>,
}

impl GestureCalendarOpenReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(true,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current() && self.authority.current()
    }

    pub(super) fn worker_current(&self, visibility: &super::RootVisibility) -> bool {
        #[cfg(windows)]
        { self.identity_current() && self.generation_signal.load(Ordering::Acquire) == self.generation
            && visibility.is_current(self.revision, true) && !visibility.has_current_visibility_request() }
        #[cfg(not(windows))]
        { let _ = visibility; false }
    }

    pub(super) fn matches_owner(&self, owner: &Arc<multi_launcher::plugins::calendar::CheckedCalendarOwner>,
        snapshot: &Arc<multi_launcher::plugins::calendar::CheckedCalendarSnapshot>) -> bool {
        self.authority.matches(owner, snapshot)
    }

    pub(super) fn root_current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
        #[cfg(windows)]
        { self.worker_current(&root.root_visibility) && !root.restart_admission.is_fenced()
            && root.native_window == Some(self.request.root)
            && root.query.read(cx).value().as_str() == self.query
            && root.gesture_calendar_open_current(&self.query, &self.row, self.generation, cx)
                .is_some_and(|authority| self.authority.same(&authority)) }
    }

    pub(super) fn presentation_current(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        self.root_current(root, cx) && current_foreground_identity() == Some(self.request.root.identity)
            && native_window_is_valid(self.request.root) && window.is_window_active()
            && !window.has_active_dialog(cx) && !window.has_active_prompt()
            && !root.root_menu_or_dialog_open(&window.context_stack())
            && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
    }

    pub(super) fn claim_presentation(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        claim_calendar_open(&self.claimed, self.presentation_current(root, window, cx))
    }

    pub(super) fn begin_clear(&self, root: &RootWindow, cx: &App) -> bool {
        self.root_current(root, cx) && self.cleared.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }

    pub(super) fn settlement_current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
        #[cfg(windows)]
        { if !self.cleared.load(Ordering::Acquire) { return self.root_current(root, cx); }
          let generation = self.generation_signal.load(Ordering::Acquire);
          self.identity_current() && !root.restart_admission.is_fenced()
            && root.native_window == Some(self.request.root)
            && root.root_visibility.is_current(self.revision, true) && !root.root_visibility.has_current_visibility_request()
            && root.query.read(cx).value().is_empty()
            && calendar_clear_generation_current(self.generation, generation,
                root.launcher_results.resolve_result(self.generation, 0, &self.query).as_ref() == Some(&self.row),
                root.launcher_results.query.is_empty()) }
    }
}

fn claim_calendar_open(claimed: &AtomicBool, current: bool) -> bool {
    current && claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
}

fn calendar_clear_generation_current(issued: u64, live: u64, original_row_current: bool, empty_results: bool) -> bool {
    (live == issued && original_row_current) || (live == issued.wrapping_add(1).max(1) && empty_results)
}

#[derive(Clone)]
pub(super) struct GestureTodoOpenReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    entry: super::todo_view::TodoSearchEntry,
    claimed: Arc<AtomicBool>,
}

impl GestureTodoOpenReceipt {
    pub(super) fn root_current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
        #[cfg(windows)]
        { gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current() && !root.restart_admission.is_fenced()
            && root.native_window == Some(self.request.root) && root.root_visibility.is_current(self.revision, true)
            && !root.root_visibility.has_current_visibility_request()
            && root.query.read(cx).value().as_str() == self.query
            && root.gesture_todo_open_current(&self.query, &self.row, self.generation, cx).as_ref() == Some(&self.entry) }
    }

    pub(super) fn presentation_current(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        self.root_current(root, cx) && checked_native_window(window).ok().flatten() == Some(self.request.root)
            && current_foreground_identity() == Some(self.request.root.identity) && window.is_window_active()
            && !window.has_active_prompt() && !window.has_active_dialog(cx)
            && !root.root_menu_or_dialog_open(&window.context_stack())
            && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
    }

    pub(super) fn claim_presentation(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        claim_calendar_open(&self.claimed, self.presentation_current(root, window, cx))
    }
}

#[derive(Clone)]
pub(super) struct GestureTimerReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    generation_signal: Arc<AtomicU64>,
    activation_epoch: u64,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
}

impl GestureTimerReceipt {
    fn current_at_generation(&self, generation: u64) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn identity_current(&self) -> bool { self.current_at_generation(self.generation) }
    pub(super) fn current(&self, guard: &external_launch::OmniGuard) -> bool {
        #[cfg(windows)]
        { self.current_at_generation(self.generation) && guard.current() && !guard.visibility.has_current_visibility_request() }
        #[cfg(not(windows))]
        { let _ = guard; false }
    }
    pub(super) fn matches(&self, query: &str, action: &Action) -> bool {
        self.query == query && self.row.action == *action && self.current_at_generation(self.generation)
    }
    pub(super) fn ui_current(&self, root: &RootWindow, command: &multi_launcher::commands::TimerCommand, cx: &App) -> bool {
        root.native_window == Some(self.request.root)
            && root.gesture_timer_create_current(&self.query, &self.row, self.generation, cx).as_ref() == Some(command)
    }
    pub(super) fn acknowledge_query_change(&self, previous: &str, next: &str, entered: bool) -> Option<GestureTimerSettlement> {
        let generation = owned_query_change_generation(self.generation, &self.query, previous, next, entered,
            self.current_at_generation(self.generation))?;
        Some(GestureTimerSettlement { receipt: self.clone(), generation })
    }
}

#[derive(Clone)]
pub(super) struct GestureTimerSettlement { receipt: GestureTimerReceipt, generation: u64 }
impl GestureTimerSettlement {
    pub(super) fn current(&self) -> bool { self.receipt.current_at_generation(self.generation) }
}

#[derive(Clone)]
pub(super) struct GestureMediaReceipt(GestureTimerReceipt);
impl GestureMediaReceipt {
    pub(super) fn identity_current(&self) -> bool { self.0.identity_current() }
    pub(super) fn current(&self, guard: &external_launch::OmniGuard) -> bool { self.0.current(guard) }
    pub(super) fn matches(&self, query: &str, action: &Action) -> bool { self.0.matches(query, action) }
    pub(super) fn ui_current(&self, root: &RootWindow, command: multi_launcher::commands::MediaCommand, cx: &App) -> bool {
        root.native_window == Some(self.0.request.root)
            && root.gesture_media_current(&self.0.query, &self.0.row, self.0.generation, cx) == Some(command)
    }
    pub(super) fn ui_action_current(&self, root: &RootWindow, action: &Action, cx: &App) -> bool {
        multi_launcher::commands::parse_action(action).ok().is_some_and(|command| match command {
            Command::Media(command) => self.ui_current(root, command, cx),
            _ => false,
        })
    }
    pub(super) fn acknowledge_query_change(&self, previous: &str, next: &str, entered: bool) -> Option<GestureTimerSettlement> {
        self.0.acknowledge_query_change(previous, next, entered)
    }
}

#[derive(Clone)]
pub(super) struct GestureTaskManagerReceipt(GestureTimerReceipt);
impl GestureTaskManagerReceipt {
    pub(super) fn identity_current(&self) -> bool { self.0.identity_current() }
    pub(super) fn current(&self, guard: &external_launch::OmniGuard) -> bool { self.0.current(guard) }
    pub(super) fn matches(&self, query: &str, action: &Action) -> bool { self.0.matches(query, action) }
    pub(super) fn ui_current(&self, root: &RootWindow, cx: &App) -> bool {
        root.native_window == Some(self.0.request.root)
            && root.gesture_task_manager_current(&self.0.query, &self.0.row, self.0.generation, cx)
    }
    pub(super) fn acknowledge_query_change(&self, previous: &str, next: &str, entered: bool) -> Option<GestureTimerSettlement> {
        self.0.acknowledge_query_change(previous, next, entered)
    }
}

#[derive(Clone)]
pub(super) struct GestureTempfileReceipt {
    receipt: GestureTimerReceipt,
    configured: std::path::PathBuf,
    secondary: Arc<external_launch::EffectGate>,
}
impl GestureTempfileReceipt {
    pub(super) fn scope_current(&self) -> bool {
        std::path::absolute(multi_launcher::plugins::tempfile::storage_dir()).ok().as_deref() == Some(self.configured.as_path())
    }
    pub(super) fn identity_current(&self) -> bool {
        self.receipt.identity_current() && self.scope_current()
    }
    pub(super) fn current(&self, guard: &external_launch::OmniGuard) -> bool {
        self.identity_current() && self.receipt.current(guard)
    }
    pub(super) fn matches(&self, query: &str, action: &Action) -> bool {
        self.identity_current() && self.receipt.matches(query, action)
    }
    pub(super) fn ui_current(&self, root: &RootWindow, command: &multi_launcher::commands::StorageCommand, cx: &App) -> bool {
        root.native_window == Some(self.receipt.request.root)
            && root.gesture_tempfile_current(&self.receipt.query, &self.receipt.row, self.receipt.generation, cx).as_ref() == Some(command)
    }
    pub(super) fn configured(&self) -> &std::path::Path { &self.configured }
    pub(super) fn secondary(&self) -> &external_launch::EffectGate { &self.secondary }
    pub(super) fn acknowledge_query_change(&self, previous: &str, next: &str, entered: bool) -> Option<GestureTimerSettlement> {
        if !self.identity_current() { return None; }
        self.receipt.acknowledge_query_change(previous, next, entered)
    }
}

#[derive(Clone)]
pub(super) struct GestureTimerMutationReceipt(GestureTimerReceipt);
impl GestureTimerMutationReceipt {
    pub(super) fn identity_current(&self) -> bool { self.0.identity_current() }
    pub(super) fn current(&self, guard: &external_launch::OmniGuard) -> bool { self.0.current(guard) }
    pub(super) fn matches(&self, query: &str, action: &Action) -> bool { self.0.matches(query, action) }
    pub(super) fn ui_current(&self, root: &RootWindow, entry: &super::timer_search::SearchRow, cx: &App) -> bool {
        root.native_window == Some(self.0.request.root)
            && root.gesture_timer_mutation_current(&self.0.query, &self.0.row, self.0.generation, cx).as_ref() == Some(entry)
    }
    pub(super) fn acknowledge_query_change(&self, previous: &str, next: &str, entered: bool) -> Option<GestureTimerSettlement> {
        self.0.acknowledge_query_change(previous, next, entered)
    }
    pub(super) fn acknowledge_refresh(&self, entered: bool) -> Option<GestureTimerSettlement> {
        (entered && self.0.identity_current()).then(|| GestureTimerSettlement {
            receipt: self.0.clone(), generation: self.0.generation.wrapping_add(1).max(1),
        })
    }
}

#[derive(Clone)]
pub(super) struct GestureTimerGuidedReceipt {
    request: Request, turn: invocation::Turn, generation: u64, activation_epoch: u64,
    generation_signal: Arc<AtomicU64>, activation_signal: Arc<AtomicU64>, settings: ProviderSettingsWitness,
    query: String, row: LauncherSearchResult, revision: u64, kind: super::timer_view::GuidedOpen,
    claimed: Arc<AtomicBool>,
}

impl GestureTimerGuidedReceipt {
    pub(super) fn kind(&self) -> super::timer_view::GuidedOpen { self.kind }

    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }

    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.identity_current() && root.root_visibility.is_current(self.revision, true)
            && !root.root_visibility.has_current_visibility_request() && !root.restart_admission.is_fenced()
            && root.native_window == Some(self.request.root)
            && root.gesture_timer_guided_current(&self.query, &self.row, self.generation, cx) == Some(self.kind) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }

    pub(super) fn source_current(&self, root: &RootWindow, source: &utility_host::ColdUtilityOrigin,
        window: &Window, cx: &App, modal: bool) -> bool {
        self.current(root, cx) && source.native == self.request.root && source.revision == self.revision
            && root.root_window.is_some_and(|host| host.window_id() == source.host.window_id())
            && window.window_handle().window_id() == source.host.window_id()
            && checked_native_window(window).ok().flatten() == Some(source.native)
            && current_foreground_identity() == Some(source.native.identity) && window.is_window_active()
            && !modal && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack())
            && source.focus.is_focused(window) && root.query.focus_handle(cx).is_focused(window)
            && root.external_owner_is_current(Some(&source.focus), window, cx)
    }

    pub(super) fn claim_admitted(&self, visibility: &RootVisibility) -> bool {
        self.identity_current() && visibility.is_current(self.revision, true)
            && self.claimed.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureStopwatchReceipt(GestureTimerReceipt);
impl GestureStopwatchReceipt {
    pub(super) fn identity_current(&self) -> bool { self.0.identity_current() }
    pub(super) fn current(&self, guard: &external_launch::OmniGuard) -> bool { self.0.current(guard) }
    pub(super) fn matches(&self, query: &str, action: &Action) -> bool { self.0.matches(query, action) }
    pub(super) fn ui_current(&self, root: &RootWindow, entry: &super::stopwatch_search::SearchRow, cx: &App) -> bool {
        root.native_window == Some(self.0.request.root)
            && root.gesture_stopwatch_current(&self.0.query, &self.0.row, self.0.generation, cx).as_ref() == Some(entry)
    }
    pub(super) fn acknowledge_query_change(&self, previous: &str, next: &str, entered: bool) -> Option<GestureTimerSettlement> {
        self.0.acknowledge_query_change(previous, next, entered)
    }
    pub(super) fn acknowledge_refresh(&self, entered: bool) -> Option<GestureTimerSettlement> {
        (entered && self.identity_current()).then(|| GestureTimerSettlement {
            receipt: self.0.clone(), generation: self.0.generation.wrapping_add(1).max(1),
        })
    }
}

#[derive(Clone)]
pub(super) struct GestureRegexOpenReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    claim: Arc<AtomicBool>,
}

impl GestureRegexOpenReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.identity_current() && !root.restart_admission.is_fenced() && root.native_window == Some(self.request.root)
            && root.root_visibility.is_current(self.revision, true) && !root.root_visibility.has_current_visibility_request()
            && root.gesture_regex_open_current(&self.query, &self.row, self.generation, cx) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    // The caller holds the visibility queue while claiming.
    pub(super) fn claim_admitted(&self) -> bool {
        self.identity_current() && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureXmlOpenReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    claim: Arc<AtomicBool>,
}

impl GestureXmlOpenReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.identity_current() && !root.restart_admission.is_fenced() && root.native_window == Some(self.request.root)
            && root.root_visibility.is_current(self.revision, true) && !root.root_visibility.has_current_visibility_request()
            && root.gesture_xml_open_current(&self.query, &self.row, self.generation, cx) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    // The caller holds the visibility queue while claiming.
    pub(super) fn claim_admitted(&self) -> bool {
        self.identity_current() && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureNoteReloadAuthority {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    generation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
}

impl GestureNoteReloadAuthority {
    pub(super) fn worker_current(&self, visibility: &RootVisibility) -> bool {
        #[cfg(windows)]
        {
        self.generation_signal.load(Ordering::Acquire) == self.generation
            && self.request.owner.is_current(&self.request.release) && !self.turn.pending() && !self.turn.help_pending()
            && self.settings.current() && visibility.is_current(self.revision, true)
            && !visibility.has_current_visibility_request()
            && native_window_is_valid(self.request.root)
            && current_foreground_identity() == Some(self.request.root.identity)
        }
        #[cfg(not(windows))]
        { let _ = visibility; false }
    }

    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        self.worker_current(&root.root_visibility) && !root.restart_admission.is_fenced()
            && root.native_window == Some(self.request.root)
            && root.gesture_note_reload_current(&self.query, &self.row, self.generation, cx)
    }

    pub(super) fn presentation_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.current(root, cx) && !modal && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack())
            && root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && checked_native_window(window).ok().flatten() == Some(self.request.root)
            && current_foreground_identity() == Some(self.request.root.identity) && window.is_window_active()
            && root.query.focus_handle(cx).is_focused(window)
            && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
    }
}

#[derive(Clone)]
pub(super) struct GesturePasteOpenReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    claim: Arc<AtomicBool>,
}

impl GesturePasteOpenReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.identity_current() && !root.restart_admission.is_fenced() && root.native_window == Some(self.request.root)
            && root.root_visibility.is_current(self.revision, true) && !root.root_visibility.has_current_visibility_request()
            && root.gesture_paste_open_current(&self.query, &self.row, self.generation, cx) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    // The caller holds the visibility queue while claiming.
    pub(super) fn claim_admitted(&self) -> bool {
        self.identity_current() && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureMarkdownOpenReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    claim: Arc<AtomicBool>,
}

impl GestureMarkdownOpenReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.identity_current() && !root.restart_admission.is_fenced() && root.native_window == Some(self.request.root)
            && root.root_visibility.is_current(self.revision, true) && !root.root_visibility.has_current_visibility_request()
            && root.gesture_markdown_open_current(&self.query, &self.row, self.generation, cx) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    // The caller holds the visibility queue while claiming.
    pub(super) fn claim_admitted(&self) -> bool {
        self.identity_current() && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureDiagramOpenReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    claim: Arc<AtomicBool>,
}

impl GestureDiagramOpenReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.identity_current() && !root.restart_admission.is_fenced() && root.native_window == Some(self.request.root)
            && root.root_visibility.is_current(self.revision, true) && !root.root_visibility.has_current_visibility_request()
            && root.gesture_diagram_open_current(&self.query, &self.row, self.generation, cx) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    // The caller holds the visibility queue while claiming.
    pub(super) fn claim_admitted(&self) -> bool {
        self.identity_current() && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureMouseSettingsReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    claim: Arc<AtomicBool>,
}

impl GestureMouseSettingsReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.identity_current() && !root.restart_admission.is_fenced() && root.native_window == Some(self.request.root)
            && root.root_visibility.is_current(self.revision, true) && !root.root_visibility.has_current_visibility_request()
            && root.gesture_mouse_settings_open_current(&self.query, &self.row, self.generation, cx) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    // The caller holds the visibility queue while claiming.
    pub(super) fn claim_admitted(&self) -> bool {
        self.identity_current() && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GesturePinboardListReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    claim: Arc<AtomicBool>,
}

impl GesturePinboardListReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.identity_current() && !root.restart_admission.is_fenced() && root.native_window == Some(self.request.root)
            && root.root_visibility.is_current(self.revision, true) && !root.root_visibility.has_current_visibility_request()
            && root.gesture_pinboard_list_current(&self.query, &self.row, self.generation, cx) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    // Called while the restart and visibility owners hold their claim locks.
    pub(super) fn claim_admitted(&self, visibility: &RootVisibility) -> bool {
        self.identity_current() && visibility.is_current(self.revision, true)
            && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureTempfileOpenReceipt {
    request: Request, turn: invocation::Turn, generation: u64, activation_epoch: u64,
    generation_signal: Arc<AtomicU64>, activation_signal: Arc<AtomicU64>, settings: ProviderSettingsWitness,
    query: String, row: LauncherSearchResult, revision: u64, claim: Arc<AtomicBool>,
}

impl GestureTempfileOpenReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.identity_current() && !root.restart_admission.is_fenced() && root.native_window == Some(self.request.root)
            && root.root_visibility.is_current(self.revision, true) && !root.root_visibility.has_current_visibility_request()
            && root.gesture_tempfile_dialog_current(&self.query, &self.row, self.generation, cx) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    // Called while the restart and visibility owners hold their claim locks.
    pub(super) fn claim_admitted(&self, visibility: &RootVisibility) -> bool {
        self.identity_current() && visibility.is_current(self.revision, true)
            && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GesturePasswordGeneratorReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    claim: Arc<AtomicBool>,
}

impl GesturePasswordGeneratorReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn worker_current(&self, visibility: &RootVisibility) -> bool {
        #[cfg(windows)]
        { self.identity_current() && visibility.is_current(self.revision, true) && !visibility.has_current_visibility_request() }
        #[cfg(not(windows))]
        { let _ = visibility; false }
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.worker_current(&root.root_visibility) && !root.restart_admission.is_fenced()
            && root.native_window == Some(self.request.root)
            && root.gesture_password_generator_current(&self.query, &self.row, self.generation, cx) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    // Called while the restart and visibility owners hold their claim locks.
    pub(super) fn claim_admitted(&self, visibility: &RootVisibility) -> bool {
        self.identity_current() && visibility.is_current(self.revision, true)
            && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureQuickNotesReceipt {
    request: Request, turn: invocation::Turn, generation: u64, activation_epoch: u64,
    generation_signal: Arc<AtomicU64>, activation_signal: Arc<AtomicU64>, settings: ProviderSettingsWitness,
    query: String, row: LauncherSearchResult, revision: u64, claim: Arc<AtomicBool>,
}

impl GestureQuickNotesReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn worker_current(&self, visibility: &RootVisibility) -> bool {
        #[cfg(windows)]
        { self.identity_current() && visibility.is_current(self.revision, true) && !visibility.has_current_visibility_request() }
        #[cfg(not(windows))]
        { let _ = visibility; false }
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.worker_current(&root.root_visibility) && !root.restart_admission.is_fenced()
            && root.native_window == Some(self.request.root)
            && root.gesture_quick_notes_current(&self.query, &self.row, self.generation, cx) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    pub(super) fn claim_admitted(&self, visibility: &RootVisibility) -> bool {
        self.identity_current() && visibility.is_current(self.revision, true)
            && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureCalculationPadReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    claim: Arc<AtomicBool>,
}

impl GestureCalculationPadReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn worker_current(&self, visibility: &RootVisibility) -> bool {
        #[cfg(windows)]
        { self.identity_current() && visibility.is_current(self.revision, true) && !visibility.has_current_visibility_request() }
        #[cfg(not(windows))]
        { let _ = visibility; false }
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.worker_current(&root.root_visibility) && !root.restart_admission.is_fenced()
            && root.native_window == Some(self.request.root)
            && root.gesture_calculation_pad_current(&self.query, &self.row, self.generation, cx) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    pub(super) fn claim_admitted(&self, visibility: &RootVisibility) -> bool {
        self.identity_current() && visibility.is_current(self.revision, true)
            && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureConvertPanelReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    claim: Arc<AtomicBool>,
}

impl GestureConvertPanelReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.identity_current() && !root.restart_admission.is_fenced() && root.native_window == Some(self.request.root)
            && root.root_visibility.is_current(self.revision, true) && !root.root_visibility.has_current_visibility_request()
            && root.gesture_convert_panel_current(&self.query, &self.row, self.generation, cx) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    // Called while the restart and visibility owners hold their claim locks.
    pub(super) fn claim_admitted(&self, visibility: &RootVisibility) -> bool {
        self.identity_current() && visibility.is_current(self.revision, true)
            && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureDateStudioReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    claim: Arc<AtomicBool>,
}

impl GestureDateStudioReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.identity_current() && !root.restart_admission.is_fenced() && root.native_window == Some(self.request.root)
            && root.root_visibility.is_current(self.revision, true) && !root.root_visibility.has_current_visibility_request()
            && root.date_gesture_studio_current(&self.query, &self.row, self.generation, cx) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    // The caller holds the visibility queue while claiming.
    pub(super) fn claim_admitted(&self) -> bool {
        self.identity_current() && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureDiffOpenReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    payload: multi_launcher::diff::query::DiffOpenPayload,
    claim: Arc<AtomicBool>,
}

impl GestureDiffOpenReceipt {
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn matches_payload(&self, payload: &multi_launcher::diff::query::DiffOpenPayload) -> bool { self.payload == *payload }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        { self.identity_current() && !root.restart_admission.is_fenced() && root.native_window == Some(self.request.root)
            && root.root_visibility.is_current(self.revision, true) && !root.root_visibility.has_current_visibility_request()
            && root.gesture_diff_open_current(&self.query, &self.row, self.generation, cx).as_ref() == Some(&self.payload) }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    // The caller holds the visibility queue while claiming.
    pub(super) fn claim_admitted(&self) -> bool {
        self.identity_current() && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureJsonOpenReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    row: LauncherSearchResult,
    revision: u64,
    intent: multi_launcher::commands::JsonUtilityIntent,
    claim: Arc<AtomicBool>,
}

impl GestureJsonOpenReceipt {
    pub(super) fn matches_intent(&self, intent: multi_launcher::commands::JsonUtilityIntent) -> bool { self.intent == intent }
    fn identity_current(&self) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        {
            self.identity_current() && !root.restart_admission.is_fenced()
                && root.native_window == Some(self.request.root) && root.root_visibility.is_current(self.revision, true)
                && !root.root_visibility.has_current_visibility_request()
                && root.gesture_json_open_current(&self.query, &self.row, self.generation, cx) == Some(self.intent)
        }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    pub(super) fn claim_admitted(&self) -> bool {
        self.identity_current() && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureSnippetsOpenReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    activation_epoch: u64,
    generation_signal: Arc<AtomicU64>,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    action: Action,
    named: Option<super::snippets::NamedEditWitness>,
    revision: u64,
    claim: Arc<AtomicBool>,
}

impl GestureSnippetsOpenReceipt {
    pub(super) fn native(&self) -> NativeWindow { self.request.root }
    pub(super) fn revision(&self) -> u64 { self.revision }
    pub(super) fn worker_current(&self) -> bool {
        gesture_omni_identity_current(
            self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending(),
        ) && self.settings.current()
    }
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        #[cfg(windows)]
        {
            self.worker_current() && !root.restart_admission.is_fenced()
                && root.native_window == Some(self.request.root) && root.root_visibility.is_current(self.revision, true)
                && !root.root_visibility.has_current_visibility_request()
                && root.query.read(cx).value().as_str() == self.query
                && match &self.named {
                    Some(expected) => root.named_snippet_edit_current(&self.query, &self.action, self.generation, cx)
                        .is_some_and(|current| expected.same(&current)),
                    None => root.snippets_gesture_open_current(&self.query, &self.action, self.generation, cx),
                }
        }
        #[cfg(not(windows))]
        { let _ = (root, cx); false }
    }
    // Called while the visibility queue is locked, after checking current().
    pub(super) fn claim_admitted(&self) -> bool {
        self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureClipboardReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    generation_signal: Arc<AtomicU64>,
    activation_epoch: u64,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    action: Action,
    claim: Arc<AtomicBool>,
    snippet_origin: Option<GestureSnippetOrigin>,
}

#[derive(Clone)]
pub(super) struct GestureWindowReceipt {
    request: Request,
    turn: invocation::Turn,
    generation: u64,
    generation_signal: Arc<AtomicU64>,
    activation_epoch: u64,
    activation_signal: Arc<AtomicU64>,
    settings: ProviderSettingsWitness,
    query: String,
    action: Action,
}

impl GestureWindowReceipt {
    fn current_at_generation(&self, generation: u64) -> bool {
        gesture_omni_identity_current(self.generation_signal.load(Ordering::Acquire) == generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending())
            && self.settings.current()
    }
    pub(super) fn current(&self) -> bool { self.current_at_generation(self.generation) }
    pub(super) fn matches(&self, query: &str, action: &Action) -> bool {
        self.query == query && self.action == *action && self.current()
    }
    pub(super) fn acknowledge_query_change(&self, previous: &str, next: &str, entered: bool) -> Option<GestureWindowSettlement> {
        let generation = owned_query_change_generation(self.generation, &self.query, previous, next, entered, self.current())?;
        Some(GestureWindowSettlement { receipt: self.clone(), generation })
    }
}

/// A desktop switch has the same release, turn and owned-query settlement rules
/// as a window switch. Its native destination is checked separately by its owner.
#[derive(Clone)]
pub(super) struct GestureDesktopReceipt(GestureWindowReceipt);

impl GestureDesktopReceipt {
    pub(super) fn current(&self) -> bool { self.0.current() }
    pub(super) fn matches(&self, query: &str, action: &Action) -> bool { self.0.matches(query, action) }
    pub(super) fn acknowledge_query_change(&self, previous: &str, next: &str, entered: bool) -> Option<GestureWindowSettlement> {
        self.0.acknowledge_query_change(previous, next, entered)
    }
}

#[derive(Clone)]
pub(super) struct GestureWindowSettlement {
    receipt: GestureWindowReceipt,
    generation: u64,
}

impl GestureWindowSettlement {
    pub(super) fn current(&self) -> bool { self.receipt.current_at_generation(self.generation) }
}

/// The foreground observation belongs to this release and its root revision.
#[derive(Clone)]
pub(super) struct GestureSnippetOrigin {
    origin: multi_launcher::active_window::ExternalForegroundWindow,
    source: ForegroundIdentity,
    root: NativeWindow,
    revision: u64,
}

#[cfg(windows)]
impl GestureSnippetOrigin {
    pub(super) fn capture(request: &Request, visibility: &RootVisibility, revision: u64) -> Option<Self> {
        let source = request.source();
        let current = || request.owner.is_current(&request.release)
            && current_foreground_identity() == Some(source)
            && visibility.is_current(revision, true)
            && !visibility.has_current_visibility_request();
        if !current() { return None; }
        let origin = if source == request.root.identity {
            if visibility.current_visible_revision(request.root) != Some(revision) { return None; }
            let saved = visibility.snippet_origin.lock().ok()?;
            saved.as_ref().filter(|(issued, _)| *issued == request.revision)?.1.clone()
        } else {
            capture_snippet_origin(Some(source))?
        };
        current().then_some(Self { origin, source, root: request.root, revision: request.revision })
    }

    fn for_request(&self, request: &Request) -> Option<multi_launcher::active_window::ExternalForegroundWindow> {
        (self.source == request.source() && self.root == request.root && self.revision == request.revision)
            .then(|| self.origin.clone())
    }
}

impl GestureClipboardReceipt {
    fn current_at_generation(&self, generation: u64) -> bool {
        gesture_omni_identity_current(
            self.generation_signal.load(Ordering::Acquire) == generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending(),
        ) && self.settings.current()
    }
    pub(super) fn current(&self) -> bool { self.current_at_generation(self.generation) }

    pub(super) fn snippet_origin(&self) -> Option<multi_launcher::active_window::ExternalForegroundWindow> {
        #[cfg(windows)]
        { self.snippet_origin.as_ref()?.for_request(&self.request) }
        #[cfg(not(windows))]
        { None }
    }

    /// Admit the one query replacement owned by a completed clipboard effect.
    pub(super) fn acknowledge_query_change(&self, previous: &str, next: &str) -> Option<GestureClipboardSettlement> {
        let generation = owned_query_change_generation(
            self.generation, &self.query, previous, next,
            self.claim.load(Ordering::Acquire), self.current(),
        )?;
        Some(GestureClipboardSettlement { receipt: self.clone(), generation })
    }
    pub(super) fn matches(&self, query: &str, action: &Action) -> bool {
        self.query == query && self.action == *action && self.current()
    }
    pub(super) fn claim(&self) -> bool {
        self.current() && self.claim.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_ok()
    }
}

#[derive(Clone)]
pub(super) struct GestureClipboardSettlement {
    receipt: GestureClipboardReceipt,
    generation: u64,
}

impl GestureClipboardSettlement {
    pub(super) fn current(&self) -> bool {
        self.receipt.current_at_generation(self.generation)
    }
}

fn owned_query_change_generation(generation: u64, issued: &str, previous: &str, next: &str, claimed: bool, current: bool) -> Option<u64> {
    (issued == previous && previous != next && claimed && current)
        .then(|| generation.wrapping_add(1).max(1))
}

#[cfg(windows)]
impl GestureProviderReceipt {
    pub(super) fn identity_current(&self) -> bool {
        gesture_omni_identity_current(
            self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release), self.turn.pending(), self.turn.help_pending(),
        ) && self.authority.current() && self.settings.current()
    }
    pub(super) fn current(&self, guard: &external_launch::OmniGuard) -> bool {
        guard.current() && !guard.visibility.has_current_visibility_request() && self.identity_current()
    }
    pub(super) fn settlement_current(&self, guard: &external_launch::OmniGuard) -> bool {
        guard.receipt_current() && !guard.visibility.has_current_visibility_request() && self.identity_current()
    }
}

impl GestureOmniReceipt {
    pub(super) fn signals_current(&self) -> bool {
        gesture_omni_identity_current(
            self.generation_signal.load(Ordering::Acquire) == self.generation,
            self.activation_signal.load(Ordering::Acquire) == self.activation_epoch,
            self.request.owner.is_current(&self.request.release),
            self.turn.pending(), self.turn.help_pending(),
        )
    }
    pub(super) fn identity_current(&self) -> bool {
        self.signals_current() && self.provider.gesture_projection_current(&self.query, &self.action, &self.source, &self.projection)
    }

    pub(super) fn root_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.identity_current() && !root.restart_admission.is_fenced()
            && root.plugin_membership_pending.is_none() && root.omni_search_enabled()
            && root.native_window == Some(self.request.root)
            && root.root_visibility.is_current(self.revision, true)
            && !root.root_visibility.has_current_visibility_request()
            && root.query.read(cx).value().as_str() == self.query
            && root.launcher_results.resolve_result(self.generation, 0, &self.query).as_ref() == Some(&self.row)
    }

    pub(super) fn presentation_current(&self, root: &RootWindow, window: &mut Window, cx: &mut App) -> bool {
        self.root_current(root, cx)
            && current_foreground_identity() == Some(self.request.root.identity)
            && native_window_is_valid(self.request.root)
            && window.is_window_active()
            && !window.has_active_dialog(cx) && !window.has_active_prompt()
            && !root.root_menu_or_dialog_open(&window.context_stack())
            && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
    }

    pub(super) fn current(&self, guard: &external_launch::OmniGuard) -> bool {
        guard.current() && self.identity_current()
            && !guard.visibility.has_current_visibility_request()
    }

    pub(super) fn settlement_current(&self, guard: &external_launch::OmniGuard) -> bool {
        // A successful launch may transfer foreground to the launched application.
        // The presentation still belongs to the original release and query turn.
        guard.receipt_current() && !guard.visibility.has_current_visibility_request() && self.identity_current()
    }
}

#[cfg(windows)]
fn omni_child_receipt(
    root: &RootWindow, request: Request, turn: invocation::Turn, generation: u64,
    activation_epoch: u64, revision: u64, query: String, row: LauncherSearchResult,
    source: multi_launcher::plugins::omni_search::OmniSource, projection: Arc<super::omni_search::Projection>,
) -> GestureOmniReceipt {
    GestureOmniReceipt {
        request, turn, generation, activation_epoch, revision, query, action: row.action.clone(), row,
        generation_signal: root.launcher_results.generation_signal.clone(),
        activation_signal: root.search_command_epoch_signal.clone(),
        provider: root.search_catalog.providers.omni.clone(), projection, source, saved: None,
    }
}

fn gesture_omni_identity_current(generation: bool, activation: bool, release: bool, pending: bool, help_pending: bool) -> bool {
    generation && activation && release && !pending && !help_pending
}

#[cfg(any(test, windows))]
fn gesture_calendar_command(action: &Action) -> Option<multi_launcher::commands::CalendarCommand> {
    let Command::Calendar(command @ (multi_launcher::commands::CalendarCommand::Open { .. }
        | multi_launcher::commands::CalendarCommand::Search { .. }
        | multi_launcher::commands::CalendarCommand::Upcoming)) = parse_action(action).ok()? else { return None; };
    Some(command)
}

#[cfg(windows)]
fn indexed_first_route(
    row: &LauncherSearchResult,
    identity: Option<&super::indexed_applications::Identity>,
    indexed: &[Action],
) -> Option<FirstRoute> {
    let authority = super::indexed_applications::admitted_result(row, identity, indexed)?;
    if !super::indexed_applications::supported_shape(&row.action) {
        return None;
    }
    let multi_launcher::commands::Command::External(command) =
        multi_launcher::commands::parse_action(&row.action).ok()? else { return None; };
    if command.namespace.is_some() || command.target != row.action.action || command.args != row.action.args {
        return None;
    }
    Some(FirstRoute::Indexed(command, authority))
}

#[cfg(any(test, windows))]
fn first_live_result(results: &LauncherSearchResults, terminal: bool, query: &str) -> Option<(LauncherSearchResult, FirstRoute)> {
    if !terminal {
        return None;
    }
    let row = results.resolve_result(results.generation, 0, query)?;
    if matches!(&row.origin, LauncherResultOrigin::Omni(_) | LauncherResultOrigin::OmniNote { .. }) { return None; }
    if parse_installed_search_invocation(row.action.clone(), ActivationSource::Gesture)
        .is_ok_and(|invocation| matches!(invocation.route, InstalledSearchRoute::HashOpen | InstalledSearchRoute::Help))
    {
        return Some((row, FirstRoute::Utility));
    }
    if row.origin != LauncherResultOrigin::Saved { return None; }
    if let Some(command) = external_launch::saved_local_application(&row.action) {
        return Some((row, FirstRoute::Saved(command)));
    }
    #[cfg(windows)]
    {
        use external_launch::AssociationKind;
        let association = external_launch::saved_shortcut(&row.action).map(|command| (command, AssociationKind::SavedShortcut))
            .or_else(|| external_launch::saved_url(&row.action).map(|command| (command, AssociationKind::SavedUrl)))
            .or_else(|| external_launch::saved_document(&row.action).map(|command| (command, AssociationKind::SavedDocument)))
            .or_else(|| super::saved_folder::candidate(&row.action).map(|command| (command, AssociationKind::SavedFolder)));
        let (command, kind) = association?;
        return Some((row, FirstRoute::SavedAssociation(command, kind)));
    }
    #[cfg(not(windows))]
    None
}

#[cfg(any(test, windows))]
fn first_result_still_current(results: &LauncherSearchResults, generation: u64, query: &str, expected: &LauncherSearchResult) -> bool {
    results.resolve_result(generation, 0, query).as_ref() == Some(expected)
}

fn gesture_note_reload_row_current(results: &LauncherSearchResults, query: &str, row: &LauncherSearchResult,
    generation: u64, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    use multi_launcher::common::query::{ActionFilterMetadata, action_matches_filters, split_action_filters};
    let (effective, filters) = split_action_filters(query);
    let mut words = effective.split_whitespace();
    let exact_query = words.next().is_some_and(|word| word.eq_ignore_ascii_case("note") || word.eq_ignore_ascii_case("notes"))
        && words.next().is_some_and(|word| word.eq_ignore_ascii_case("reload")) && words.next().is_none();
    exact_query && enabled.is_none_or(|plugins| plugins.contains("notes"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "notes")
        && results.resolve_result(generation, 0, query).is_some_and(|first| first == *row
            && matches!(&first.origin, LauncherResultOrigin::Provider(name) if name == "notes")
            && search_providers::note_reload_action_is_stock(&first.action)
            && action_matches_filters(&ActionFilterMetadata::from_action(&first.action), &filters))
}

#[cfg(windows)]
pub(super) struct PendingExecution {
    request: Request,
    accepted_revision: u64,
    generation_before_change: u64,
    activation_epoch: u64,
    query: String,
    source: ActivationSource,
    turn: invocation::Turn,
    snippet_origin: Option<GestureSnippetOrigin>,
}

/// Owned once by the deferred dispatch for a specific terminal publication.
#[cfg(windows)]
struct FirstResult {
    execution: PendingExecution,
    generation: u64,
    row: LauncherSearchResult,
    route: FirstRoute,
}

fn is_launcher_toggle(action: &Action) -> bool {
    parse_command(action.clone(), None, ActivationSource::Gesture).is_ok_and(|invocation| {
        matches!(invocation.command, Command::Launcher(multi_launcher::commands::LauncherCommand::Toggle))
    })
}

pub(super) const fn toggle_destination(visible: bool) -> bool {
    !visible
}

#[derive(Clone)]
pub(super) struct Request {
    pub owner: Arc<GpuiGestureOwner>,
    pub release: GestureRelease,
    pub root: NativeWindow,
    pub revision: u64,
}

impl Request {
    pub fn source(&self) -> ForegroundIdentity {
        let source = self.release.foreground;
        ForegroundIdentity {
            hwnd: source.hwnd,
            process_id: source.process_id,
            thread_id: source.thread_id,
        }
    }
    pub fn current(
        &self,
        root: NativeWindow,
        foreground: Option<ForegroundIdentity>,
        revision: u64,
        fenced: bool,
    ) -> bool {
        receipt_current(
            self.root == root,
            foreground == Some(self.source()),
            self.revision == revision,
            fenced,
            self.owner.is_current(&self.release),
        )
    }
    pub fn outcome(&self) -> Option<QueryOutcome> {
        admitted_query_outcome(self.release.action.clone())
    }
}

#[cfg(test)]
mod tests {
    use crate::gpui_frontend::LauncherResultOrigin;
    use super::super::ForegroundIdentity;
    use super::super::query_set_outcome_text;

    #[::core::prelude::v1::test]
    fn gesture_note_reload_requires_complete_exact_provider_first_row() {
        use super::{gesture_note_reload_row_current, LauncherSearchResult, LauncherSearchResults};
        use super::super::search_providers::note_reload_action;
        use std::collections::{HashMap, HashSet};
        for query in ["note reload", "  NoTeS ReLoAd ", "kind:note note reload"] {
            let row = LauncherSearchResult { action: note_reload_action().unwrap(),
                origin: LauncherResultOrigin::Provider("notes".into()), display_label: None, hide_description: false };
            let mut results = LauncherSearchResults::default();
            results.replace(query.into(), vec![row.clone(), row.clone()], Default::default(), 2);
            let generation = results.generation;
            assert!(gesture_note_reload_row_current(&results, query, &row, generation, None, None));
            assert!(!gesture_note_reload_row_current(&results, query, &row, generation + 1, None, None));
            assert!(!gesture_note_reload_row_current(&results, query, &row, generation, Some(&HashSet::new()), None));
            let caps = HashMap::from([("notes".into(), Vec::new())]);
            assert!(!gesture_note_reload_row_current(&results, query, &row, generation, None, Some(&caps)));
            let mut forged = row.clone();
            forged.action.args = Some("extra".into());
            results.actions[0] = forged.clone();
            assert!(!gesture_note_reload_row_current(&results, query, &forged, generation, None, None));
            forged = row.clone();
            forged.origin = LauncherResultOrigin::CachedCommand;
            results.actions[0] = forged.clone();
            assert!(!gesture_note_reload_row_current(&results, query, &forged, generation, None, None));
            results.actions = vec![forged, row.clone()];
            assert!(!gesture_note_reload_row_current(&results, query, &row, generation, None, None));
            for other in ["note", "note re", "note reload extra", "note reload:all", "note list"] {
                results.query = other.into();
                results.actions = vec![row.clone()];
                assert!(!gesture_note_reload_row_current(&results, other, &row, generation, None, None));
            }
        }
    }

    #[::core::prelude::v1::test]
    fn gesture_note_reload_fake_effect_claim_is_revocable_and_one_shot() {
        use super::super::{execute_checked_note_reload, NoteReloadWork, external_launch::EffectGate, search_providers::note_reload_action};
        use std::cell::Cell;
        let action = note_reload_action().unwrap();
        let effects = Cell::new(0);
        let history = Cell::new(0);
        let gate = EffectGate::default();
        let execute = || execute_checked_note_reload(&action, || gate.claim(|| true),
            |_| { effects.set(effects.get() + 1); Ok(()) },
            || { history.set(history.get() + 1); });
        assert!(matches!(execute(), NoteReloadWork::Succeeded(())));
        assert!(matches!(execute(), NoteReloadWork::Superseded));
        let revoked = EffectGate::default();
        assert!(revoked.revoke_pending());
        let result = execute_checked_note_reload(&action, || revoked.claim(|| true),
            |_| { effects.set(effects.get() + 1); Ok(()) },
            || { history.set(history.get() + 1); });
        assert!(matches!(result, NoteReloadWork::Superseded));
        assert_eq!((effects.get(), history.get()), (1, 1));
    }

    #[test]
    fn calendar_open_claim_is_one_shot_and_clear_accepts_only_owned_generation() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let claimed = AtomicBool::new(false);
        assert!(!super::claim_calendar_open(&claimed, false));
        assert!(!claimed.load(Ordering::Acquire));
        assert!(super::claim_calendar_open(&claimed, true));
        assert!(!super::claim_calendar_open(&claimed, true));
        let current = super::calendar_clear_generation_current;
        assert!(current(7, 7, true, false));
        assert!(!current(7, 7, false, true));
        assert!(current(7, 8, false, true));
        assert!(!current(7, 8, false, false));
        assert!(!current(7, 9, true, true));
        assert!(current(u64::MAX, 1, false, true));
    }

    #[::core::prelude::v1::test]
    fn direct_provider_settings_epoch_revokes_claim_and_settlement() {
        use std::sync::{Arc, atomic::{AtomicU64, Ordering}};
        use super::super::external_launch::EffectGate;
        let signal = Arc::new(AtomicU64::new(4));
        let witness = super::ProviderSettingsWitness { signal: signal.clone(), epoch: 4 };
        let gate = EffectGate::default();
        assert!(witness.current());
        signal.fetch_add(1, Ordering::AcqRel); // settings staging
        assert!(!gate.claim(|| witness.current()));
        assert!(!witness.current()); // terminal presentation is stale too
        signal.fetch_add(1, Ordering::AcqRel); // cancellation or adoption
        assert!(!witness.current());
        let fresh = super::ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
        assert!(gate.claim(|| fresh.current()));
        assert!(!gate.claim(|| fresh.current()));
    }

    #[::core::prelude::v1::test]
    fn same_query_gesture_omni_settlement_rejects_superseded_release_or_turn() {
        let current = super::gesture_omni_identity_current;
        assert!(current(true, true, true, false, false));
        // Query text and result generation can remain unchanged across releases.
        assert!(!current(true, true, false, false, false));
        assert!(!current(false, true, true, false, false));
        assert!(!current(true, false, true, false, false));
        assert!(!current(true, true, true, true, false));
        assert!(!current(true, true, true, false, true));
    }

    #[::core::prelude::v1::test]
    fn claimed_gesture_query_clear_allows_only_its_own_generation_for_hide() {
        use std::sync::atomic::{AtomicU64, Ordering};

        let generation = AtomicU64::new(7);
        let activation = AtomicU64::new(4);
        let settings = AtomicU64::new(2);
        let expected = super::owned_query_change_generation(7, "cs alias", "cs alias", "", true, true).unwrap();
        assert_eq!(expected, 8);
        assert_eq!(super::owned_query_change_generation(7, "cs alias", "other", "", true, true), None);
        assert_eq!(super::owned_query_change_generation(7, "cs alias", "cs alias", "cs alias", true, true), None);
        assert_eq!(super::owned_query_change_generation(7, "cs alias", "cs alias", "", false, true), None);
        assert_eq!(super::owned_query_change_generation(7, "cs alias", "cs alias", "", true, false), None);

        let current = |release, pending, help_pending| {
            super::gesture_omni_identity_current(
                generation.load(Ordering::Acquire) == expected,
                activation.load(Ordering::Acquire) == 4,
                release, pending, help_pending,
            ) && settings.load(Ordering::Acquire) == 2
        };
        assert!(!current(true, false, false));
        generation.store(8, Ordering::Release);
        assert!(current(true, false, false));
        assert!(!current(false, false, false));
        assert!(!current(true, true, false));
        assert!(!current(true, false, true));
        generation.store(9, Ordering::Release);
        assert!(!current(true, false, false));
        generation.store(8, Ordering::Release);
        activation.store(5, Ordering::Release);
        assert!(!current(true, false, false));
        activation.store(4, Ordering::Release);
        settings.store(3, Ordering::Release);
        assert!(!current(true, false, false));
        assert_eq!(super::owned_query_change_generation(u64::MAX, "cs alias", "cs alias", "", true, true), Some(1));
    }

    #[::core::prelude::v1::test]
    fn gesture_calendar_admits_only_navigation_commands() {
        let action = |value: &str| Action { label: "Calendar".into(), desc: "Calendar".into(),
            action: value.into(), args: None };
        for value in ["calendar:open", "calendar:open:week", "calendar:search:project", "calendar:upcoming"] {
            assert!(super::gesture_calendar_command(&action(value)).is_some(), "{value}");
        }
        for value in ["calendar:add:test", "calendar:snooze", "note:open:test", "query:calendar"] {
            assert!(super::gesture_calendar_command(&action(value)).is_none(), "{value}");
        }
    }
    use super::{
        LauncherSearchResults, admitted_query_outcome, committed_return_target, first_live_result, first_result_still_current,
        is_launcher_toggle, owns_native_show, query_outcome,
        receipt_current, supersedes_pending_gesture, toggle_destination,
    };
    use multi_launcher::actions::Action;
    use multi_launcher::commands::{ActivationSource, QueryPolicy, VisibilityPolicy};
    #[::core::prelude::v1::test]
    fn gesture_receipt_requires_exact_root_foreground_revision_and_binding() {
        assert!(receipt_current(true, true, true, false, true));
        assert!(!receipt_current(false, true, true, false, true));
        assert!(!receipt_current(true, false, true, false, true));
        assert!(!receipt_current(true, true, false, false, true));
        assert!(!receipt_current(true, true, true, true, true));
        assert!(!receipt_current(true, true, true, false, false));
    }
    #[::core::prelude::v1::test]
    fn gesture_query_uses_stock_show_and_exact_text() {
        let action = Action {
            label: "gesture".into(),
            desc: "Mouse gesture".into(),
            action: "query:  exact text".into(),
            args: None,
        };
        let outcome = query_outcome(action).unwrap();
        assert_eq!(outcome.query, QueryPolicy::Set("  exact text".into()));
        assert_eq!(outcome.visibility, VisibilityPolicy::Show);
        assert!(outcome.restore && outcome.focus && outcome.move_cursor_end);
        assert!(query_set_outcome_text(&outcome).is_some());
        let show = Action {
            label: "show".into(),
            desc: "Mouse gesture".into(),
            action: "launcher:show".into(),
            args: Some("  literal: 東京".into()),
        };
        let outcome = query_outcome(show).unwrap();
        assert_eq!(query_set_outcome_text(&outcome), Some("  literal: 東京"));
        let other = Action {
            label: "other".into(),
            desc: "Mouse gesture".into(),
            action: "launcher:toggle".into(),
            args: None,
        };
        assert!(query_outcome(other.clone()).is_none());
        assert!(is_launcher_toggle(&other));
        let multiline = Action {
            label: "gesture".into(),
            desc: "Mouse gesture".into(),
            action: "query:one\ntwo".into(),
            args: None,
        };
        assert!(query_set_outcome_text(&query_outcome(multiline).unwrap()).is_none());
    }

    #[::core::prelude::v1::test]
    fn gesture_query_execute_preserves_exact_text_and_source() {
        let action = |value: &str| Action {
            label: "gesture".into(), desc: "Mouse gesture".into(), action: value.into(), args: None,
        };
        let admitted = admitted_query_outcome(action("queryexec:  hash 東京  ")).unwrap();
        assert_eq!(query_set_outcome_text(&admitted.set), Some("  hash 東京  "));
        assert_eq!(admitted.execute, Some(ActivationSource::Gesture));
        assert!(query_outcome(action("queryexec:hash")).is_none());
        for invalid in ["queryexec:", "queryexec:   ", "queryexec:one\ntwo"] {
            assert!(admitted_query_outcome(action(invalid)).is_none());
        }
    }

    #[::core::prelude::v1::test]
    fn gesture_query_execute_only_claims_actual_terminal_row_zero() {
        let action = |value: &str, args: Option<&str>| Action {
            label: value.into(), desc: "Test row".into(), action: value.into(), args: args.map(str::to_owned),
        };
        let mut results = LauncherSearchResults::default();
        let hash = action("hash:open", None);
        results.replace_test_actions("hash".into(), vec![hash.clone()], Default::default(), 10);
        let generation = results.generation;
        let (row, _) = first_live_result(&results, true, "hash").unwrap();
        assert_eq!(row.action, hash);
        assert!(first_result_still_current(&results, generation, "hash", &row));
        results.replace_test_actions("hash".into(), vec![hash.clone()], Default::default(), 10);
        assert!(!first_result_still_current(&results, generation, "hash", &row));
        assert!(first_live_result(&results, false, "hash").is_none());
        assert!(first_live_result(&results, true, "other").is_none());
        results.actions[0].origin = LauncherResultOrigin::Omni(
            multi_launcher::plugins::omni_search::OmniSource::Note);
        assert!(first_live_result(&results, true, "hash").is_none());
        for first in [action("queryexec:hash", None), action("query:hash", None), action("launcher:toggle", None),
            action("process:kill:42", None), action("process:switch:42", None)] {
            results.replace_test_actions("hash".into(), vec![first, hash.clone()], Default::default(), 10);
            assert!(first_live_result(&results, true, "hash").is_none());
        }
        results.replace_test_actions("hash".into(), Vec::new(), Default::default(), 10);
        assert!(first_live_result(&results, true, "hash").is_none());
    }

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn indexed_gesture_requires_current_exact_first_index_row() {
        use super::{indexed_first_route, FirstRoute, LauncherResultOrigin};
        use crate::gpui_frontend::indexed_applications::Identity;
        use std::sync::{Arc, atomic::{AtomicBool, Ordering}};

        let action = Action {
            label: "App".into(), desc: r"\\?\C:\Apps\example.exe".into(),
            action: r"\\?\C:\Apps\example.exe".into(), args: None,
        };
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions("app".into(), vec![action.clone(), action.clone()], Default::default(), 10);
        results.actions[0].origin = LauncherResultOrigin::Indexed { generation: 7, index: 0 };
        let row = results.resolve_result(results.generation, 0, "app").unwrap();
        let live = Arc::new(AtomicBool::new(true));
        let identity = Identity {
            generation: 7, roots: vec![r"C:\Apps".into()],
            raw_actions: Arc::new(vec![action.clone(), action.clone()]), authority: live.clone(),
        };
        let indexed = vec![action.clone(), action.clone()];
        let Some(FirstRoute::Indexed(command, authority)) = indexed_first_route(&row, Some(&identity), &indexed) else {
            panic!("expected exact indexed row");
        };
        assert_eq!(command.target, action.action);
        assert!(authority.is_current());
        let mut changed = row.clone();
        changed.action.label = "changed".into();
        assert!(indexed_first_route(&changed, Some(&identity), &indexed).is_none());
        changed = row.clone();
        changed.origin = LauncherResultOrigin::Indexed { generation: 8, index: 0 };
        assert!(indexed_first_route(&changed, Some(&identity), &indexed).is_none());
        assert!(indexed_first_route(&row, Some(&identity), &[]).is_none());
        live.store(false, Ordering::Release);
        assert!(!authority.is_current());
        assert!(indexed_first_route(&row, Some(&identity), &indexed).is_none());
    }

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn gesture_query_execute_admits_only_exact_saved_executable_row() {
        use super::{FirstRoute, LauncherResultOrigin};

        let action = Action {
            label: "Saved app".into(),
            desc: "Test row".into(),
            action: r"C:\Apps\example.exe".into(),
            args: Some(r#"  --name "two words"  "#.into()),
        };
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions("app".into(), vec![action.clone()], Default::default(), 10);
        let (row, FirstRoute::Saved(command)) = first_live_result(&results, true, "app").unwrap() else {
            panic!("expected a saved executable");
        };
        assert_eq!(row.action, action);
        assert_eq!(command.target, action.action);
        assert_eq!(command.args, action.args);
        assert!(!first_result_still_current(&results, results.generation, "different", &row));

        results.actions[0].origin = LauncherResultOrigin::Indexed { generation: 1, index: 0 };
        assert!(!first_result_still_current(&results, results.generation, "app", &row));
        assert!(first_live_result(&results, true, "app").is_none());
        for target in [
            "example.exe", r"C:example.exe", r"\\server\share\example.exe",
            "https:///missing-host", "launcher:toggle",
        ] {
            let unsupported = Action { action: target.into(), ..action.clone() };
            results.replace_test_actions("app".into(), vec![unsupported, action.clone()], Default::default(), 10);
            assert!(first_live_result(&results, true, "app").is_none(), "{target}");
        }
    }

    #[cfg(windows)]
    #[::core::prelude::v1::test]
    fn saved_associations_require_exact_first_saved_row_and_supported_shape() {
        use super::{external_launch::AssociationKind, FirstRoute, LauncherResultOrigin};

        for (target, kind) in [
            (r"C:\Apps\example.lnk", AssociationKind::SavedShortcut),
            (r"C:\Docs\report.pdf", AssociationKind::SavedDocument),
            (r"C:\Docs", AssociationKind::SavedFolder),
            ("https://example.com/page", AssociationKind::SavedUrl),
        ] {
            let action = Action { label: "App".into(), desc: "Test".into(), action: target.into(), args: None };
            let mut results = LauncherSearchResults::default();
            results.replace_test_actions("app".into(), vec![action.clone()], Default::default(), 10);
            let (row, FirstRoute::SavedAssociation(command, actual)) = first_live_result(&results, true, "app").unwrap() else {
                panic!("expected saved association");
            };
            assert_eq!(actual, kind);
            assert_eq!(command.target, target);
            assert!(!first_result_still_current(&results, results.generation, "other", &row));
            results.actions[0].origin = LauncherResultOrigin::Indexed { generation: 1, index: 0 };
            assert!(first_live_result(&results, true, "app").is_none());
        }
    }
    #[::core::prelude::v1::test]
    fn gesture_toggle_uses_the_opposite_visibility_edge() {
        assert!(toggle_destination(false));
        assert!(!toggle_destination(true));
    }
    #[::core::prelude::v1::test]
    fn established_visibility_requests_take_priority_over_gestures() {
        assert!(supersedes_pending_gesture(true, false, true));
        assert!(!supersedes_pending_gesture(true, true, true));
        assert!(supersedes_pending_gesture(true, true, false));
        assert!(!supersedes_pending_gesture(false, false, false));
    }
    #[::core::prelude::v1::test]
    fn gesture_commit_preserves_prior_return_target_when_root_was_foreground() {
        let root = ForegroundIdentity {
            hwnd: 1,
            process_id: 2,
            thread_id: 3,
        };
        let previous = ForegroundIdentity {
            hwnd: 4,
            process_id: 5,
            thread_id: 6,
        };
        let external = ForegroundIdentity {
            hwnd: 7,
            process_id: 8,
            thread_id: 9,
        };
        assert_eq!(
            committed_return_target(Some(previous), root, root),
            Some(previous)
        );
        assert_eq!(
            committed_return_target(Some(previous), external, root),
            Some(external)
        );
    }
    #[::core::prelude::v1::test]
    fn failed_show_compensation_uses_effect_ownership_not_source_authority() {
        assert!(owns_native_show(true, true, true, true));
        assert!(!owns_native_show(true, false, true, true));
        assert!(!owns_native_show(true, true, false, true));
        assert!(!owns_native_show(true, true, true, false));
        assert!(!owns_native_show(false, true, true, true));
    }
}

impl RootWindow {
    pub(super) fn gesture_note_reload_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> bool {
        !self.plugin_membership_uncertain && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "notes")
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_note_reload_row_current(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
            && note_reload_result_is_current(&self.search_catalog.providers, &self.search_catalog.commands,
                query, row, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    pub(super) fn clipboard_undo_current(&self, query: &str, row: &LauncherSearchResult, generation: u64)
        -> Option<Arc<multi_launcher::clipboard_modify::model::ClipboardModifierCatalog>> {
        if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "clipboard_modify")
            || self.plugin_membership_uncertain
            || self.plugin_membership_pending == Some(multi_launcher::settings::PluginMembershipTarget::ClipboardModify)
            || self.launcher_results.actions.iter().filter(|candidate| *candidate == row).count() != 1
        { return None; }
        let (raw, effective, issued, catalog) = self.clipboard_modify_startup.published.as_ref()?;
        if raw != query || *issued != generation || self.launcher_results.generation != generation
            || *effective != multi_launcher::common::query::split_action_filters(query).0
            || !search_providers::clipboard_catalog_is_current(&self.search_catalog.providers.clipboard_modify_catalog(), catalog)
            || !super::clipboard_modify_view::current_undo_provider(effective, &row.action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
        { return None; }
        Some(catalog.clone())
    }

    pub(super) fn clipboard_execution_current(&self, query: &str, row: &LauncherSearchResult, generation: u64)
        -> Option<(multi_launcher::clipboard_modify::parser::ClipboardModifyIntent,
            Arc<multi_launcher::clipboard_modify::model::ClipboardModifierCatalog>, String)> {
        use multi_launcher::clipboard_modify::actions::{decode_action_payload, ClipboardModifyActionPayload};
        if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "clipboard_modify")
            || self.plugin_membership_uncertain || self.plugin_membership_pending == Some(multi_launcher::settings::PluginMembershipTarget::ClipboardModify)
            || self.enabled_plugins.as_ref().is_some_and(|set| !set.contains("clipboard_modify"))
            || !multi_launcher::settings::provider_search_capability_enabled(self.enabled_capabilities.as_ref(), "clipboard_modify")
            || self.launcher_results.actions.iter().filter(|candidate| *candidate == row).count() != 1
        { return None; }
        let (raw, effective, issued, catalog) = self.clipboard_modify_startup.published.as_ref()?;
        if raw != query || *issued != generation || self.launcher_results.generation != generation
            || *effective != multi_launcher::common::query::split_action_filters(query).0
            || !search_providers::clipboard_catalog_is_current(&self.search_catalog.providers.clipboard_modify_catalog(), catalog)
        { return None; }
        let intent = multi_launcher::plugins::clipboard_modify::execution_from_catalog(effective, &row.action, catalog)?;
        let payload: ClipboardModifyActionPayload = decode_action_payload(row.action.args.as_deref()?).ok()?;
        let canonical = match payload {
            ClipboardModifyActionPayload::ExecuteAdHocStages { canonical_command, .. }
            | ClipboardModifyActionPayload::ExecuteTemplate { canonical_command, .. }
            | ClipboardModifyActionPayload::ExecuteSavedPipeline { canonical_command, .. } => canonical_command,
            _ => return None,
        };
        Some((intent, catalog.clone(), canonical))
    }

    #[cfg(windows)]
    pub(super) fn apply_gesture_query_outcome(
        &mut self,
        outcome: QueryOutcome,
        request: &Request,
        snippet_origin: Option<GestureSnippetOrigin>,
        accepted_revision: u64,
        turn: invocation::Turn,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let query = query_set_outcome_text(&outcome.set).ok_or("Unsupported Mouse Gestures query outcome.")?;
        let pending = outcome.execute.map(|source| PendingExecution {
            request: request.clone(), accepted_revision, activation_epoch: self.search_command_epoch,
            generation_before_change: self.launcher_results.generation, query: query.to_owned(), source, turn, snippet_origin,
        });
        // Kit emits Change for replace_all, including an identical single-line value.
        // Install only after the accepted replacement, before its queued event runs.
        self.gesture_query_execute = None;
        self.apply_query_set_outcome(outcome.set, permit, window, cx)?;
        self.gesture_query_execute = pending;
        Ok(())
    }

    #[cfg(windows)]
    pub(super) fn take_gesture_query_execution(&mut self, query: &str) -> Option<PendingExecution> {
        let execution = self.gesture_query_execute.take().filter(|execution| {
            execution.query == query && execution.generation_before_change == self.launcher_results.generation
                && execution.activation_epoch == self.search_command_epoch
        });
        self.window_search.expect_gesture_query(execution.as_ref().map(|_| query));
        self.search_catalog.providers.virtual_desktop.expect_gesture(execution.as_ref().map(|_| query));
        execution
    }

    #[cfg(windows)]
    pub(super) fn schedule_gesture_query_execution(&mut self, execution: PendingExecution, terminal: bool, cx: &mut Context<Self>) {
        let query = execution.query.clone();
        let execution = match self.search_catalog.providers.browser_tabs.defer_gesture(execution, &query, self.launcher_results.generation) {
            Ok(()) => return,
            Err(execution) => execution,
        };
        let execution = if !terminal {
            let query = execution.query.clone();
            match self.search_catalog.providers.virtual_desktop.defer_gesture(execution, &query, self.launcher_results.generation) {
                Ok(()) => return,
                Err(execution) => execution,
            }
        } else { execution };
        if !terminal && super::window_search::query_is_windows(&execution.query) {
            let query = execution.query.clone();
            self.window_search.defer_gesture(execution, &query, self.launcher_results.generation);
            return;
        }
        if !terminal && super::file_search::typed_query(&execution.query) {
            let query = execution.query.clone();
            self.file_search_probe.defer_gesture(execution, &query, self.launcher_results.generation);
            return;
        }
        let execution = if !terminal {
            let query = execution.query.clone();
            match self.calculator_search.defer_gesture(execution, &query, self.launcher_results.generation) {
                Ok(()) => return,
                Err(execution) => execution,
            }
        } else { execution };
        // Wait only for the already-admitted local/cached IP sample. The public
        // network refresh can update Search later and never reexecutes this request.
        let query = execution.query.clone();
        let execution = match self.search_catalog.providers.ip.defer_gesture(execution, &query, self.launcher_results.generation) {
            Ok(()) => return,
            Err(execution) => execution,
        };
        let first = first_live_result(&self.launcher_results, terminal, &execution.query).or_else(|| {
            if !terminal { return None; }
            let row = self.launcher_results.resolve_result(self.launcher_results.generation, 0, &execution.query)?;
            if matches!(&row.origin, LauncherResultOrigin::StopwatchSearch(_)) {
                let entry = self.gesture_stopwatch_current(&execution.query, &row, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::Stopwatch(entry, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "calculator") {
                if row.action.action == "calc:pad" {
                    if !self.gesture_calculation_pad_current(&execution.query, &row, self.launcher_results.generation, cx) { return None; }
                    let signal = self.favorite_effect_settings_epoch.clone();
                    let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                    return Some((row, FirstRoute::CalculationPad(settings)));
                }
                let scalar = self.calculator_gesture_copy_current(&execution.query, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::Calculator(scalar, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "unit_convert") {
                let text = self.unit_gesture_copy_current(&execution.query, &row.action, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::UnitConvert(text, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "base_convert") {
                let text = self.base_gesture_copy_current(&execution.query, &row.action, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::BaseConvert(text, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "text_case") {
                let text = self.text_case_gesture_copy_current(&execution.query, &row.action, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::TextCase(text, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "date_arithmetic") {
                if row.action.action == "date:studio" {
                    if !self.date_gesture_studio_current(&execution.query, &row, self.launcher_results.generation, cx) { return None; }
                    let signal = self.favorite_effect_settings_epoch.clone();
                    let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                    return Some((row, FirstRoute::DateStudio(settings)));
                }
                let text = self.date_gesture_copy_current(&execution.query, &row.action, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::DateArithmetic(text, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "file_search") {
                let receipt = self.gesture_file_search_current(&execution.query, &row, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::FileSearch(receipt, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "timer") {
                if let Some(kind) = self.gesture_timer_guided_current(&execution.query, &row, self.launcher_results.generation, cx) {
                    let signal = self.favorite_effect_settings_epoch.clone();
                    let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                    return Some((row, FirstRoute::TimerGuided(kind, settings)));
                }
                let command = self.gesture_timer_create_current(&execution.query, &row, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::TimerCreate(command, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "media") {
                let command = self.gesture_media_current(&execution.query, &row, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::Media(command, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "task_manager") {
                if !self.gesture_task_manager_current(&execution.query, &row, self.launcher_results.generation, cx) { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::TaskManager(settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "tempfile") {
                if self.gesture_tempfile_dialog_current(&execution.query, &row, self.launcher_results.generation, cx) {
                    let signal = self.favorite_effect_settings_epoch.clone();
                    let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                    return Some((row, FirstRoute::TempfileOpen(settings)));
                }
                let command = self.gesture_tempfile_current(&execution.query, &row, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::Tempfile(command, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::TimerMutation(_)) {
                let entry = self.gesture_timer_mutation_current(&execution.query, &row, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::TimerMutation(entry, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "ip") {
                let authority = self.ip_gesture_copy_current(&execution.query, &row.action, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::Ip(authority, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "timestamp") {
                let text = self.timestamp_gesture_copy_current(&execution.query, &row.action, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::Timestamp(text, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "windows") {
                if !self.window_search_membership_enabled() || self.plugin_membership_uncertain
                    || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending) { return None; }
                let authority = self.window_search.gesture_switch_authority(self.launcher_results.generation, &row)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::WindowSwitch(authority, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "browser_tabs") {
                let receipt = self.gesture_browser_switch_current(&execution.query, &row, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::BrowserSwitch(receipt, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "virtual_desktop") {
                let (authority, _) = self.gesture_virtual_desktop_current(&execution.query, &row, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::DesktopSwitch(authority, settings)));
            }
            if row.action.action == "snippet:dialog" {
                if !self.snippets_gesture_open_current(&execution.query, &row.action, self.launcher_results.generation, cx) { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::SnippetsOpen(settings)));
            }
            if row.action.action.starts_with("snippet:edit:") {
                let witness = self.named_snippet_edit_current(&execution.query, &row.action, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::SnippetEdit(witness, settings)));
            }
            if row.action.action.starts_with("snippet:run:") {
                if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "snippets")
                    || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
                { return None; }
                let (entry, snapshot, owner) = self.named_snippet_run_current(&execution.query, &row.action, self.launcher_results.generation)?;
                if !super::snippets::gesture_run_supported(&entry) { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::Snippet(entry, snapshot, owner, settings)));
            }
            if row.action.action == "clipboard_modify:undo" {
                if self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending) { return None; }
                let catalog = self.clipboard_undo_current(&execution.query, &row, self.launcher_results.generation)?;
                let witness = multi_launcher::clipboard_modify::runtime::clipboard_service().undo_witness()?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::ClipboardUndo(witness, catalog, settings)));
            }
            if row.action.action == "note:reload" {
                if !self.gesture_note_reload_current(&execution.query, &row, self.launcher_results.generation, cx) { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::NoteReload(settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "notes") && row.action.action == "note:dialog" {
                if !self.gesture_quick_notes_current(&execution.query, &row, self.launcher_results.generation, cx) { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::QuickNotes(settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Note { .. }) {
                let (version, note) = self.gesture_note_search_current(&execution.query, &row, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::NoteOpen(version, note, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::TodoEdit(_)) {
                let entry = self.gesture_todo_open_current(&execution.query, &row, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::TodoOpen(entry, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "calendar") {
                let authority = self.gesture_calendar_open_current(&execution.query, &row, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::CalendarOpen(authority, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "clipboard") {
                if self.gesture_clipboard_history_current(&execution.query, &row, self.launcher_results.generation, cx) {
                    let signal = self.favorite_effect_settings_epoch.clone();
                    let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                    return Some((row, FirstRoute::ClipboardHistoryOpen(settings)));
                }
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "json_utility") {
                let intent = self.gesture_json_open_current(&execution.query, &row, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::JsonOpen(intent, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "diff") {
                let payload = self.gesture_diff_open_current(&execution.query, &row, self.launcher_results.generation, cx)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::DiffOpen(payload, settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "regex_tester") {
                if !self.gesture_regex_open_current(&execution.query, &row, self.launcher_results.generation, cx) { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::RegexOpen(settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "xml_toolkit") {
                if !self.gesture_xml_open_current(&execution.query, &row, self.launcher_results.generation, cx) { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::XmlOpen(settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "markdown_studio") {
                if !self.gesture_markdown_open_current(&execution.query, &row, self.launcher_results.generation, cx) { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::MarkdownOpen(settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "paste_sequence")
                && row.action.action == "paste:open" {
                if !self.gesture_paste_open_current(&execution.query, &row, self.launcher_results.generation, cx) { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::PasteOpen(settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "diagram_studio") {
                if !self.gesture_diagram_open_current(&execution.query, &row, self.launcher_results.generation, cx) { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::DiagramOpen(settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "mouse") {
                if !self.gesture_mouse_settings_open_current(&execution.query, &row, self.launcher_results.generation, cx) { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::MouseSettingsOpen(settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "pinboard") {
                if !self.gesture_pinboard_list_current(&execution.query, &row, self.launcher_results.generation, cx) { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::PinboardList(settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "random") {
                if !self.gesture_password_generator_current(&execution.query, &row, self.launcher_results.generation, cx) { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::PasswordGenerator(settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "convert_panel") {
                if !self.gesture_convert_panel_current(&execution.query, &row, self.launcher_results.generation, cx) { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::ConvertPanel(settings)));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "clipboard_modify") {
                if let Some(section) = self.clipboard_gesture_open_current(&execution.query, &row.action, self.launcher_results.generation, cx) {
                    let signal = self.favorite_effect_settings_epoch.clone();
                    let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                    return Some((row, FirstRoute::ClipboardOpen(section, settings)));
                }
            }
            if row.action.action == "clipboard_modify:execute" {
                if self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending) { return None; }
                let (intent, catalog, canonical) = self.clipboard_execution_current(&execution.query, &row, self.launcher_results.generation)?;
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::Clipboard(intent, catalog, canonical, settings)));
            }
            if let LauncherResultOrigin::OmniNote { version, note } = &row.origin {
                if self.plugin_membership_pending.is_some() || !self.omni_search_enabled()
                    || !super::omni_search::notes_enabled(self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref(),
                        self.search_catalog.providers.omni.settings().include_notes) { return None; }
                let projection = self.search_catalog.providers.omni.terminal_projection(&execution.query)?;
                if !self.search_catalog.providers.omni.gesture_projection_current(&execution.query, &row.action,
                    &multi_launcher::plugins::omni_search::OmniSource::Note, &projection)
                    || !projection.note_for(&row.action).is_some_and(|(v, n)| v == *version && n == *note) { return None; }
                let route = FirstRoute::OmniNote { version: *version, note: note.clone(), projection };
                return Some((row, route));
            }
            if let LauncherResultOrigin::Omni(source) = &row.origin {
                if *source == multi_launcher::plugins::omni_search::OmniSource::Todo {
                    if self.plugin_membership_pending.is_some() || !self.omni_search_enabled() || !self.todo_membership_enabled()
                        || !matches!(multi_launcher::commands::parse_action(&row.action),
                            Ok(Command::Todo(multi_launcher::commands::TodoCommand::Done { .. }))) { return None; }
                    let projection = self.search_catalog.providers.omni.terminal_projection(&execution.query)?;
                    if !self.search_catalog.providers.omni.gesture_projection_current(&execution.query, &row.action, source, &projection) { return None; }
                    let (owner, receipt, scope, revision) = projection.todo_for(&row.action)?;
                    let catalog = self.omni_search.current_authority()?;
                    return Some((row, FirstRoute::OmniTodo { owner, receipt, scope, revision, catalog, projection }));
                }
                if *source == multi_launcher::plugins::omni_search::OmniSource::Calendar {
                    if self.plugin_membership_pending.is_some() || !self.omni_search_enabled() { return None; }
                    let projection = self.search_catalog.providers.omni.terminal_projection(&execution.query)?;
                    if !self.search_catalog.providers.omni.gesture_projection_current(&execution.query, &row.action, source, &projection) { return None; }
                    let command = gesture_calendar_command(&row.action)?;
                    let (owner, snapshot, scope, revision) = projection.calendar_for(&row.action)?;
                    let catalog = self.omni_search.current_authority()?;
                    return Some((row, FirstRoute::OmniCalendar { command, owner, snapshot, scope, revision, catalog, projection }));
                }
                if self.plugin_membership_pending.is_some() || !self.omni_search_enabled() || !super::omni_search::supported_child(source, &row.action)
                    || !matches!(source, multi_launcher::plugins::omni_search::OmniSource::App { .. }
                        | multi_launcher::plugins::omni_search::OmniSource::Folder
                        | multi_launcher::plugins::omni_search::OmniSource::Bookmark) { return None; }
                let projection = self.search_catalog.providers.omni.terminal_projection(&execution.query)?;
                if !self.search_catalog.providers.omni.launch_projection_current(&execution.query, &row.action, source, &projection) { return None; }
                let (catalog, target, command) = self.resolve_omni_launch(source, &row.action)?;
                let route = FirstRoute::Omni { source: source.clone(), projection, catalog, target, command };
                return Some((row, route));
            }
            if matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "processes") {
                let enabled = plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
                let authority = self.search_catalog.providers.processes.identity(
                    &execution.query, &row.action, enabled.as_deref(), self.enabled_capabilities.as_ref())?;
                return Some((row, FirstRoute::Process(authority)));
            }
            if let Some((kind, command)) = external_launch::provider_association(&row.origin, &row.action) {
                if self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending) { return None; }
                let enabled = plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
                let authority = self.search_catalog.providers.association_authority(kind, &execution.query,
                    &row.action, enabled.as_deref(), self.enabled_capabilities.as_ref())?;
                if self.plugin_membership_uncertain { return None; }
                let signal = self.favorite_effect_settings_epoch.clone();
                let settings = ProviderSettingsWitness { epoch: signal.load(Ordering::Acquire), signal };
                return Some((row, FirstRoute::ProviderAssociation(command, kind, authority, settings)));
            }
            let indexed = self.search_catalog.actions.get(self.search_catalog.saved_count..)?;
            let route = indexed_first_route(&row, self.indexed_applications.snapshot.as_ref(), indexed)?;
            Some((row, route))
        });
        let Some((row, route)) = first else { self.finish_window_gesture_dispatch(); return; };
        let Some(window) = self.root_window else { self.finish_window_gesture_dispatch(); return; };
        let result = FirstResult { execution, generation: self.launcher_results.generation, row, route };
        let root = cx.entity();
        cx.defer(move |app| {
            let updated = update_kit_window_content(window, &root, app, |root, window, cx| {
                root.activate_gesture_first_result(result, window, cx);
                root.finish_window_gesture_dispatch();
            });
            if updated.is_err() {
                let _ = root.update(app, |root, _| root.finish_window_gesture_dispatch());
            }
        });
    }

    #[cfg(windows)]
    fn finish_window_gesture_dispatch(&mut self) {
        if self.window_search.finish_gesture_dispatch() {
            self.root_visibility.notify_window_search();
        }
    }

    #[cfg(windows)]
    fn activate_gesture_first_result(
        &mut self,
        result: FirstResult,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let FirstResult { execution, generation, row, route } = result;
        let PendingExecution { request, accepted_revision, activation_epoch, query, source, turn, snippet_origin, .. } = execution;
        let origin = LauncherResultActivationOrigin::DeferredGesture;
        if source != ActivationSource::Gesture
            || self.search_command_epoch != activation_epoch
            || self.native_window != Some(request.root)
            || checked_native_window(window).ok().flatten() != Some(request.root)
            || current_foreground_identity() != Some(request.root.identity)
            || !self.root_visibility.is_current(accepted_revision, true)
            || self.root_visibility.has_current_visibility_request()
            || self.restart_admission.is_fenced()
            || !self.gesture_query_destination_available(window, cx)
            || !self.launcher_result_activation_is_live(origin, window, cx)
            || self.query.read(cx).value().as_ref() != query.as_str()
            || !first_result_still_current(&self.launcher_results, generation, &query, &row)
            || self.pending_search_save.blocks_result(&row)
            || !request.owner.is_current(&request.release)
            || turn.pending() || turn.help_pending()
        {
            return;
        }
        match route {
            FirstRoute::Utility => self.activate_launcher_result(generation, 0, source, origin, window, cx),
            FirstRoute::SnippetsOpen(settings) => {
                if !settings.current() || !self.snippets_gesture_open_current(&query, &row.action, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureSnippetsOpenReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, action: row.action,
                    named: None,
                    revision: accepted_revision, claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_snippets(receipt, window, cx);
            }
            FirstRoute::SnippetEdit(witness, settings) => {
                if !settings.current() || !self.named_snippet_edit_current(&query, &row.action, generation, cx)
                    .is_some_and(|current| witness.same(&current)) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureSnippetsOpenReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action,
                    named: Some(witness.clone()), revision: accepted_revision, claim: Arc::new(AtomicBool::new(false)) };
                self.start_gesture_named_snippet(witness, query, generation, receipt, window, cx);
            }
            FirstRoute::NoteOpen(version, note, settings) => {
                if !settings.current() || !self.gesture_note_search_current(&query, &row, generation, cx)
                    .is_some_and(|(v, n)| v == version && Arc::ptr_eq(&n, &note)) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = Arc::new(GestureNoteReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, version });
                if receipt.presentation_current(self, window, cx) { self.open_gesture_note(note.as_ref().clone(), version, receipt, window, cx); }
            }
            FirstRoute::CalendarOpen(authority, settings) => {
                if !settings.current() || !self.gesture_calendar_open_current(&query, &row, generation, cx)
                    .is_some_and(|current| authority.same(&current)) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = Arc::new(GestureCalendarOpenReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), row,
                    revision: accepted_revision, authority, claimed: Arc::new(AtomicBool::new(false)),
                    cleared: Arc::new(AtomicBool::new(false)) });
                if receipt.presentation_current(self, window, cx) { self.open_gesture_calendar_direct(query, receipt, window, cx); }
            }
            FirstRoute::TodoOpen(entry, settings) => {
                if !settings.current() || self.gesture_todo_open_current(&query, &row, generation, cx).as_ref() != Some(&entry) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = Arc::new(GestureTodoOpenReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, entry: entry.clone(), claimed: Arc::new(AtomicBool::new(false)) });
                self.present_gesture_todo(entry, receipt, window, cx);
            }
            FirstRoute::FileSearch(scoped, settings) => {
                if !settings.current() { return; }
                let Some(current) = self.gesture_file_search_current(&query, &row, generation, cx) else { return; };
                if !scoped.same_scope(&current) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = Arc::new(GestureFileSearchReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), visibility: self.root_visibility.clone(),
                    admission: self.restart_admission.clone(), revision: accepted_revision, query: query.clone(),
                    action: row.action.clone(), claimed: Arc::new(AtomicBool::new(false)) });
                self.open_gesture_file_search(scoped.with_gesture(receipt), window, cx);
            }
            FirstRoute::TimerGuided(kind, settings) => {
                if !settings.current() || self.gesture_timer_guided_current(&query, &row, generation, cx) != Some(kind) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureTimerGuidedReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row, revision: accepted_revision,
                    kind, claimed: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_timer_guided(receipt, window, cx);
            }
            FirstRoute::TimerCreate(command, settings) => {
                if !settings.current() || self.gesture_timer_create_current(&query, &row, generation, cx).as_ref() != Some(&command) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureTimerReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), row: row.clone() };
                self.start_gesture_timer(row.action, command, query, receipt, window, cx);
            }
            FirstRoute::TimerMutation(entry, settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || self.gesture_timer_mutation_current(&query, &row, generation, cx).as_ref() != Some(&entry) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureTimerMutationReceipt(GestureTimerReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), row });
                self.start_gesture_timer_mutation(entry, query, generation, activation_epoch, receipt, window, cx);
            }
            FirstRoute::Media(command, settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || self.gesture_media_current(&query, &row, generation, cx) != Some(command) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureMediaReceipt(GestureTimerReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), row: row.clone() });
                self.start_gesture_media(row.action, command, query, receipt, window, cx);
            }
            FirstRoute::TaskManager(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.gesture_task_manager_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureTaskManagerReceipt(GestureTimerReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), row: row.clone() });
                self.start_gesture_task_manager(row.action, query, receipt, window, cx);
            }
            FirstRoute::TempfileOpen(settings) => {
                if !settings.current() || !self.gesture_tempfile_dialog_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureTempfileOpenReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row, revision: accepted_revision,
                    claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_tempfile(receipt, window, cx);
            }
            FirstRoute::Tempfile(command, settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || self.gesture_tempfile_current(&query, &row, generation, cx).as_ref() != Some(&command) { return; }
                let Ok(configured) = std::path::absolute(multi_launcher::plugins::tempfile::storage_dir()) else { return; };
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureTempfileReceipt {
                    receipt: GestureTimerReceipt { request, turn, generation, activation_epoch, settings,
                        generation_signal: self.launcher_results.generation_signal.clone(),
                        activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), row: row.clone() },
                    configured, secondary: Arc::new(external_launch::EffectGate::default()),
                };
                self.start_gesture_tempfile(row.action, command, query, receipt, window, cx);
            }
            FirstRoute::Stopwatch(entry, settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || self.gesture_stopwatch_current(&query, &row, generation, cx).as_ref() != Some(&entry) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureStopwatchReceipt(GestureTimerReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), row });
                self.start_gesture_stopwatch(entry, query, generation, activation_epoch, receipt, window, cx);
            }
            FirstRoute::Calculator(scalar, settings) => {
                if !settings.current() || self.calculator_gesture_copy_current(&query, generation, cx).as_ref() != Some(&scalar) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureClipboardReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone(),
                    claim: Arc::new(AtomicBool::new(false)), snippet_origin: None };
                self.start_gesture_calculator_copy(row.action, scalar, query, receipt, accepted_revision, window, cx);
            }
            FirstRoute::CalculationPad(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.gesture_calculation_pad_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureCalculationPadReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_calculation_pad(receipt, window, cx);
            }
            FirstRoute::NoteReload(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.gesture_note_reload_current(&query, &row, generation, cx) { return; }
                let authority = GestureNoteReloadAuthority { request, turn, generation,
                    generation_signal: self.launcher_results.generation_signal.clone(), settings,
                    query: query.clone(), row: row.clone(), revision: accepted_revision };
                // The checked reload owner claims the command epoch once.
                self.start_note_reload_with_gesture(generation, 0, query, row, source, Some(authority), window, cx);
            }
            FirstRoute::QuickNotes(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.gesture_quick_notes_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureQuickNotesReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_quick_notes(receipt, window, cx);
            }
            FirstRoute::UnitConvert(text, settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || self.unit_gesture_copy_current(&query, &row.action, generation, cx).as_ref() != Some(&text)
                { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureClipboardReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone(),
                    claim: Arc::new(AtomicBool::new(false)), snippet_origin: None };
                self.start_gesture_unit_copy(row.action, text, query, receipt, accepted_revision, window, cx);
            }
            FirstRoute::BaseConvert(text, settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || self.base_gesture_copy_current(&query, &row.action, generation, cx).as_ref() != Some(&text)
                { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureClipboardReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone(),
                    claim: Arc::new(AtomicBool::new(false)), snippet_origin: None };
                self.start_gesture_base_copy(row.action, text, query, receipt, accepted_revision, window, cx);
            }
            FirstRoute::TextCase(text, settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || self.text_case_gesture_copy_current(&query, &row.action, generation, cx).as_ref() != Some(&text)
                { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureClipboardReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone(),
                    claim: Arc::new(AtomicBool::new(false)), snippet_origin: None };
                self.start_gesture_text_case_copy(row.action, text, query, receipt, accepted_revision, window, cx);
            }
            FirstRoute::DateArithmetic(text, settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || self.date_gesture_copy_current(&query, &row.action, generation, cx).as_ref() != Some(&text)
                { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureClipboardReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone(),
                    claim: Arc::new(AtomicBool::new(false)), snippet_origin: None };
                self.start_gesture_date_copy(row.action, text, query, receipt, accepted_revision, window, cx);
            }
            FirstRoute::DateStudio(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.date_gesture_studio_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureDateStudioReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_date_studio(receipt, window, cx);
            }
            FirstRoute::Snippet(entry, snapshot, owner, settings) => {
                if !matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "snippets")
                    || !settings.current() || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
                    || !super::snippets::gesture_run_supported(&entry)
                    || !self.named_snippet_run_current(&query, &row.action, generation).is_some_and(|(live, published, live_owner)|
                        live == entry && published.generation == snapshot.generation
                        && Arc::ptr_eq(&published.entries, &snapshot.entries) && Arc::ptr_eq(&live_owner, &owner))
                { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureClipboardReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone(),
                    claim: Arc::new(AtomicBool::new(false)), snippet_origin };
                self.start_gesture_snippet_run(row.action, entry, snapshot, owner, query, source, receipt, window, cx);
            }
            FirstRoute::ClipboardUndo(witness, catalog, settings) => {
                if !settings.current() || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
                    || multi_launcher::clipboard_modify::runtime::clipboard_service().undo_witness() != Some(witness)
                    || !self.clipboard_undo_current(&query, &row, generation).is_some_and(|live| Arc::ptr_eq(&live, &catalog))
                { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureClipboardReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone(),
                    claim: Arc::new(AtomicBool::new(false)), snippet_origin: None };
                self.start_checked_gesture_clipboard_undo(row.action, query, source, witness, catalog, receipt, window, cx);
            }
            FirstRoute::ClipboardHistoryOpen(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.gesture_clipboard_history_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureClipboardReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone(),
                    claim: Arc::new(AtomicBool::new(false)), snippet_origin: None };
                self.open_gesture_clipboard_history(row, query, receipt, accepted_revision, window, cx);
            }
            FirstRoute::JsonOpen(intent, settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || self.gesture_json_open_current(&query, &row, generation, cx) != Some(intent) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureJsonOpenReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), row: row.clone(),
                    revision: accepted_revision, intent, claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_json(intent, receipt, window, cx);
            }
            FirstRoute::DiffOpen(payload, settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || self.gesture_diff_open_current(&query, &row, generation, cx).as_ref() != Some(&payload) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureDiffOpenReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, payload: payload.clone(), claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_diff(payload, receipt, window, cx);
            }
            FirstRoute::RegexOpen(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.gesture_regex_open_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureRegexOpenReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_regex(receipt, window, cx);
            }
            FirstRoute::XmlOpen(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.gesture_xml_open_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureXmlOpenReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_xml(receipt, window, cx);
            }
            FirstRoute::PasteOpen(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.gesture_paste_open_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GesturePasteOpenReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_paste(receipt, window, cx);
            }
            FirstRoute::MarkdownOpen(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.gesture_markdown_open_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureMarkdownOpenReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_markdown(receipt, window, cx);
            }
            FirstRoute::DiagramOpen(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.gesture_diagram_open_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureDiagramOpenReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_diagram(receipt, window, cx);
            }
            FirstRoute::MouseSettingsOpen(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.gesture_mouse_settings_open_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureMouseSettingsReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_mouse_settings(receipt, window, cx);
            }
            FirstRoute::PinboardList(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.gesture_pinboard_list_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GesturePinboardListReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_pinboard_list(receipt, window, cx);
            }
            FirstRoute::PasswordGenerator(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.gesture_password_generator_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GesturePasswordGeneratorReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_password_generator(receipt, window, cx);
            }
            FirstRoute::ConvertPanel(settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || !self.gesture_convert_panel_current(&query, &row, generation, cx) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureConvertPanelReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query, row,
                    revision: accepted_revision, claim: Arc::new(AtomicBool::new(false)) };
                self.open_gesture_convert_panel(receipt, window, cx);
            }
            FirstRoute::ClipboardOpen(section, settings) => {
                if !settings.current() || self.clipboard_gesture_open_current(&query, &row.action, generation, cx) != Some(section)
                    || self.external_launch.operation_pending() { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureClipboardReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone(),
                    claim: Arc::new(AtomicBool::new(false)), snippet_origin: None };
                self.open_gesture_clipboard_modify(section, row.action, query, receipt, accepted_revision, window, cx);
            }
            FirstRoute::Clipboard(intent, catalog, canonical, settings) => {
                if !settings.current() || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
                    || !self.clipboard_execution_current(&query, &row, generation).is_some_and(|(live, shared, command)|
                        live == intent && Arc::ptr_eq(&shared, &catalog) && command == canonical) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureClipboardReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone(),
                    claim: Arc::new(AtomicBool::new(false)), snippet_origin: None };
                self.start_clipboard_execute(row.action, intent, catalog, canonical, query, source, Some(receipt), window, cx);
            }
            FirstRoute::Timestamp(text, settings) => {
                if !settings.current() || self.external_launch.operation_pending()
                    || self.timestamp_gesture_copy_current(&query, &row.action, generation, cx).as_ref() != Some(&text)
                { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureClipboardReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone(),
                    claim: Arc::new(AtomicBool::new(false)), snippet_origin: None };
                self.start_gesture_timestamp_copy(row.action, text, query, receipt, accepted_revision, window, cx);
            }
            FirstRoute::Ip(authority, settings) => {
                if !settings.current() || !authority.live() || self.external_launch.operation_pending()
                    || !self.ip_gesture_copy_current(&query, &row.action, generation, cx)
                        .is_some_and(|current| current.value() == authority.value())
                { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureClipboardReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone(),
                    claim: Arc::new(AtomicBool::new(false)), snippet_origin: None };
                self.start_gesture_ip_copy(row.action, authority, query, receipt, accepted_revision, window, cx);
            }
            FirstRoute::Process(authority) => {
                let enabled = plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
                if authority.live() && self.search_catalog.providers.processes.current(
                    &query, &row.action, enabled.as_deref(), self.enabled_capabilities.as_ref()) {
                    self.start_gesture_process_switch(row.action, authority, query, request, turn, window, cx);
                }
            }
            FirstRoute::WindowSwitch(authority, settings) => {
                if !settings.current() || !self.window_search_membership_enabled() || self.plugin_membership_uncertain
                    || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
                    || self.external_launch.operation_pending()
                    || !self.window_search.gesture_switch_current(&authority, generation, &row)
                    || !authority.target_current() { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureWindowReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone() };
                self.start_gesture_window_switch(row.action, authority, query, receipt, window, cx);
            }
            FirstRoute::BrowserSwitch(authority, settings) => {
                let Some(current) = self.gesture_browser_switch_current(&query, &row, generation, cx) else { return; };
                if !settings.current() || !authority.same_source(&current) || self.external_launch.operation_pending() { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let gesture = GestureWindowReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone() };
                self.start_gesture_browser_switch(row, current, query, generation, gesture, window, cx);
            }
            FirstRoute::DesktopSwitch(authority, settings) => {
                let Some((current, catalog)) = self.gesture_virtual_desktop_current(&query, &row, generation, cx) else { return; };
                if !settings.current() || self.external_launch.operation_pending() || !authority.same_gesture_switch(&current) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureDesktopReceipt(GestureWindowReceipt { request, turn, generation, activation_epoch, settings,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(), query: query.clone(), action: row.action.clone() });
                self.start_gesture_virtual_desktop(row.action, current, catalog, query, receipt, window, cx);
            }
            FirstRoute::ProviderAssociation(command, kind, authority, settings) => {
                let enabled = plugin_editor::effective_membership(self.enabled_plugins.as_ref(), self.plugin_membership_pending);
                if self.plugin_membership_uncertain || self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
                    || !authority.current() || !settings.current()
                    || external_launch::provider_association(&row.origin, &row.action).as_ref() != Some(&(kind, command.clone()))
                    || self.search_catalog.providers.association_authority(kind, &query, &row.action,
                        enabled.as_deref(), self.enabled_capabilities.as_ref()).is_none() { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = GestureProviderReceipt {
                    request, turn, generation, activation_epoch, kind, authority, settings, query: query.clone(), action: row.action.clone(),
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(),
                };
                let guard = external_launch::OmniGuard { catalog: Arc::new(AtomicBool::new(true)),
                    lease: Arc::new(AtomicBool::new(true)), effect_gate: Arc::new(external_launch::EffectGate::default()),
                    visibility: self.root_visibility.clone(), revision: accepted_revision,
                    native: receipt.request.root, admission: self.restart_admission.clone() };
                self.start_omni_launch(row.action, command, external_launch::OmniTarget::GestureProvider(Box::new(receipt)),
                    guard, query, source, window, cx);
            }
            FirstRoute::OmniNote { version, note, projection } => {
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = Arc::new(omni_child_receipt(self, request, turn, generation, activation_epoch,
                    accepted_revision, query, row, multi_launcher::plugins::omni_search::OmniSource::Note, projection));
                if receipt.presentation_current(self, window, cx) {
                    self.open_checked_note(note.as_ref().clone(), version, note_editor::OpenOrigin::GestureOmni { receipt }, window, cx);
                }
            }
            FirstRoute::OmniCalendar { command, owner, snapshot, scope, revision, catalog, projection } => {
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = Arc::new(omni_child_receipt(self, request, turn, generation, activation_epoch,
                    accepted_revision, query.clone(), row.clone(), multi_launcher::plugins::omni_search::OmniSource::Calendar, projection));
                if !receipt.presentation_current(self, window, cx) { return; }
                match command {
                    multi_launcher::commands::CalendarCommand::Open { .. } => {
                        self.open_gesture_calendar(query, receipt, snapshot, scope, revision, catalog, window, cx);
                    }
                    command @ (multi_launcher::commands::CalendarCommand::Search { .. }
                        | multi_launcher::commands::CalendarCommand::Upcoming) => {
                        let native = receipt.request.root;
                        self.start_gesture_calendar_query(row.action, command, owner, snapshot, scope, revision,
                            catalog, query, native, receipt, window, cx);
                    }
                    _ => {}
                }
            }
            FirstRoute::OmniTodo { owner, receipt: todo, scope, revision, catalog, projection } => {
                if !self.todo_membership_enabled() || !self.omni_search_enabled() { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = omni_child_receipt(self, request, turn, generation, activation_epoch,
                    accepted_revision, query.clone(), row.clone(), multi_launcher::plugins::omni_search::OmniSource::Todo, projection);
                if !receipt.presentation_current(self, window, cx) { return; }
                let guard = external_launch::OmniGuard { catalog, lease: Arc::new(AtomicBool::new(true)),
                    effect_gate: Arc::new(external_launch::EffectGate::default()), visibility: self.root_visibility.clone(),
                    revision: accepted_revision, native: receipt.request.root, admission: self.restart_admission.clone() };
                self.start_gesture_omni_todo(row.action, owner, todo, scope, revision, guard, receipt, query, source, window, cx);
            }
            FirstRoute::Omni { source: child, projection, catalog, target, command } => {
                if self.plugin_membership_pending.is_some() || !self.omni_search_enabled()
                    || !self.search_catalog.providers.omni.launch_projection_current(&query, &row.action, &child, &projection)
                    || !self.resolve_omni_launch(&child, &row.action).is_some_and(|(current, _, current_command)|
                        Arc::ptr_eq(&current, &catalog) && current_command == command) { return; }
                let activation_epoch = self.claim_search_command_epoch();
                let saved = matches!(&child, multi_launcher::plugins::omni_search::OmniSource::App { ordinal, .. }
                    if *ordinal < self.search_catalog.saved_count).then(|| self.search_catalog.canonical_saved.clone());
                let receipt = GestureOmniReceipt {
                    request, turn, generation, activation_epoch,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(),
                    provider: self.search_catalog.providers.omni.clone(), projection, source: child,
                    query: query.clone(), action: row.action.clone(), saved,
                    row: row.clone(), revision: accepted_revision,
                };
                let guard = external_launch::OmniGuard {
                    catalog, lease: Arc::new(AtomicBool::new(true)), effect_gate: Arc::new(external_launch::EffectGate::default()),
                    visibility: self.root_visibility.clone(), revision: accepted_revision,
                    native: receipt.request.root, admission: self.restart_admission.clone(),
                };
                self.start_omni_launch(row.action, command,
                    external_launch::OmniTarget::Gesture(Box::new(target), Box::new(receipt)),
                    guard, query, source, window, cx);
            }
            route => {
                let (command, indexed, association) = match route {
                    FirstRoute::JsonOpen(..) => return,
                    FirstRoute::DiffOpen(..) => return,
                    FirstRoute::RegexOpen(..) => return,
                    FirstRoute::XmlOpen(..) => return,
                    FirstRoute::MarkdownOpen(..) => return,
                    FirstRoute::PasteOpen(..) => return,
                    FirstRoute::DiagramOpen(..) => return,
                    FirstRoute::MouseSettingsOpen(..) => return,
                    FirstRoute::PinboardList(..) => return,
                    FirstRoute::PasswordGenerator(..) => return,
                    FirstRoute::ConvertPanel(..) => return,
                    FirstRoute::CalculationPad(..) => return,
                    FirstRoute::QuickNotes(..) => return,
                    FirstRoute::NoteReload(..) => return,
                    FirstRoute::Saved(command) => (command, None, None),
                    FirstRoute::SavedAssociation(command, kind) => (command, None, Some(kind)),
                    FirstRoute::Indexed(command, authority) => (command, Some(authority), None),
                    FirstRoute::Utility | FirstRoute::Clipboard(..) | FirstRoute::ClipboardUndo(..) | FirstRoute::ClipboardOpen(..) | FirstRoute::ClipboardHistoryOpen(..) | FirstRoute::SnippetsOpen(..) | FirstRoute::SnippetEdit(..) | FirstRoute::NoteOpen(..) | FirstRoute::CalendarOpen(..) | FirstRoute::TodoOpen(..) | FirstRoute::FileSearch(..) | FirstRoute::TimerCreate(..) | FirstRoute::Stopwatch(..) | FirstRoute::Calculator(..) | FirstRoute::UnitConvert(..) | FirstRoute::BaseConvert(..) | FirstRoute::TextCase(..) | FirstRoute::DateArithmetic(..) | FirstRoute::DateStudio(..) | FirstRoute::Timestamp(..) | FirstRoute::Ip(..) | FirstRoute::Snippet(..) | FirstRoute::Process(_) | FirstRoute::WindowSwitch(..) | FirstRoute::DesktopSwitch(..) | FirstRoute::ProviderAssociation(..) | FirstRoute::Omni { .. }
                    | FirstRoute::TimerGuided(..) | FirstRoute::TimerMutation(..) | FirstRoute::Media(..) | FirstRoute::TaskManager(..) | FirstRoute::Tempfile(..) | FirstRoute::TempfileOpen(..) | FirstRoute::BrowserSwitch(..) | FirstRoute::OmniNote { .. } | FirstRoute::OmniCalendar { .. } | FirstRoute::OmniTodo { .. } => return,
                };
                if indexed.is_none() && !self.search_catalog.canonical_saved.contains(&row.action) { return; }
                if let Some(authority) = indexed.as_ref() {
                    let Some(actions) = self.search_catalog.actions.get(self.search_catalog.saved_count..) else { return; };
                    if !authority.is_current() || indexed_first_route(&row, self.indexed_applications.snapshot.as_ref(), actions).is_none() { return; }
                }
                let activation_epoch = self.claim_search_command_epoch();
                let receipt = external_launch::GestureSavedReceipt {
                    request, turn, generation, activation_epoch,
                    generation_signal: self.launcher_results.generation_signal.clone(),
                    activation_signal: self.search_command_epoch_signal.clone(),
                    canonical: self.search_catalog.canonical_saved.clone(),
                    canonical_revision: self.search_catalog.canonical_revision,
                    canonical_epoch: self.search_catalog.canonical_epoch.clone(),
                    indexed,
                    association,
                };
                let guard = external_launch::OmniGuard {
                    catalog: Arc::new(AtomicBool::new(true)), lease: Arc::new(AtomicBool::new(true)),
                    effect_gate: Arc::new(external_launch::EffectGate::default()),
                    visibility: self.root_visibility.clone(), revision: accepted_revision,
                    native: receipt.request.root, admission: self.restart_admission.clone(),
                };
                self.start_gesture_saved(row.action, command, receipt, guard, query, window, cx);
            }
        }
    }

    pub(super) fn start_gesture_dispatch(
        &mut self,
        startup_error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if let Some(error) = startup_error {
            self.gesture_status = Some(format!("Mouse Gestures unavailable: {error}"));
        }
        let Some(owner) = self.gesture_owner.clone() else {
            return;
        };
        let wake = self.gesture_wake.clone();
        cx.spawn(async move |root, cx| {
            while wake.wait().await {
                let releases = owner.take();
                let status = owner.take_status();
                if root
                    .update(cx, |root, cx| {
                        root.refresh_hotkey_directory(cx);
                        if let Some(status) = status {
                            root.gesture_status =
                                status.map(|error| format!("Mouse Gestures: {error}"));
                        }
                        for release in releases {
                            let Some(native) = root.native_window else {
                                continue;
                            };
                            let revision = release.visibility_revision;
                            let request = Request {
                                owner: owner.clone(),
                                release,
                                root: native,
                                revision,
                            };
                            if request.current(
                                native,
                                current_foreground_identity(),
                                request.revision,
                                root.restart_admission.is_fenced(),
                            ) && native_window_is_valid(NativeWindow {
                                identity: request.source(),
                            }) {
                                if is_launcher_toggle(&request.release.action) {
                                    root.root_visibility.queue_visible(RootVisibilityRequest::GestureToggle(request));
                                } else if request.outcome().is_some() {
                                    root.root_visibility.queue_visible(RootVisibilityRequest::GestureQuery(request));
                                } else {
                                    root.start_gesture_external(request, cx);
                                }
                            }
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
}
