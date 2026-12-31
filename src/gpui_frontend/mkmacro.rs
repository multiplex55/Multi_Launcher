use super::*;
use gpui_kit::base::Selectable;
use gpui_kit::base::input::{InputTransferReceipt, TextareaTransferReceipt};
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::mkmacro::{
    MAX_DELAY_MS, MkAction, MkDelayMode, MkDelayPayload, MkMacro, MkMacroAuthoringBaseline,
    MkMacroDocument, MkMacroStore, MkStep, RecordingInsertError, RecordingPlan, RecordingTarget,
    repair_ids,
};

mod action_draft;
mod diagnostics;
mod jump;
use multi_launcher::launcher::jump_mode::TargetKind;
mod else_authoring;
mod outline;
mod authoring;
pub(super) mod children;
pub(super) mod recording_review;
mod floating;
mod folders;
pub(super) mod playback;
mod invocation_parameters;
mod packages;
mod inbox;
pub(super) mod named;
#[cfg(windows)]
mod launcher_command;
#[cfg(windows)]
mod runtime_prompt;
mod playback_properties;
mod playback_hotkey;
mod recording_controls;
#[cfg(windows)]
pub(super) use recording_controls::drain_recorder_shortcuts;
mod properties_presentation;
mod signature_editor;
mod runtime_inspector;
mod repeat_authoring;
mod step_clipboard;
mod step_fields;
mod step_folding;
mod step_search;
pub(super) use children::{CATALOG_KEY, EDITOR_KEY};
pub(super) use floating::{DEFAULT_SIZE, FLOATING_KEY, MAX_SIZE, MIN_SIZE, render_current_frame};

pub(super) const TITLE: &str = "Mouse/Keyboard Macros";
pub(super) const KEY: &str = "mkmacro";

pub(super) fn opener(query: &str) -> Option<Action> {
    query
        .trim()
        .eq_ignore_ascii_case(KEY)
        .then(multi_launcher::plugins::mkmacro::open_action)
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&std::collections::HashSet<String>>,
    capabilities: Option<&std::collections::HashMap<String, Vec<String>>>,
) -> bool {
    enabled.is_none_or(|plugins| plugins.contains(KEY))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, KEY)
        && opener(query).as_ref() == Some(action)
}

#[cfg(test)]
fn add_macro(document: &mut MkMacroDocument) -> Option<u64> {
    multi_launcher::mkmacro::editor_mutation::create_macro_in_folder(document, None)
}

fn action_edit_matches(original: &MkAction, replacement: &MkAction) -> bool {
    // Capturing a chord or a single key converts the existing editor in place.
    if matches!((original, replacement),
        (MkAction::WindowState { .. }, MkAction::WindowState { .. })
        | (MkAction::KeyPress(_), MkAction::Hotkey(_))
        | (MkAction::Hotkey(_), MkAction::KeyPress(_))
    ) {
        return true;
    }
    match (
        action_draft::Kind::of(original),
        action_draft::Kind::of(replacement),
    ) {
        (Some(original), Some(replacement)) => original == replacement,
        (None, None) => original == replacement,
        _ => false,
    }
}

fn update_delay(
    mut payload: MkDelayPayload,
    mode: MkDelayMode,
    values: [&str; 3],
) -> Result<MkDelayPayload, &'static str> {
    let parse = |value: &str| {
        value
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|value| *value <= MAX_DELAY_MS)
            .ok_or("Enter a whole delay from 0 to 86400000 milliseconds.")
    };
    payload.mode = mode;
    match mode {
        MkDelayMode::Fixed => {
            payload.fixed_ms = parse(values[0])?;
            // Both modes share a draft. Keep a complete inactive range, but
            // never replace the saved pair with a partial or reversed edit.
            if let (Ok(min), Ok(max)) = (parse(values[1]), parse(values[2]))
                && min <= max
            {
                payload.minimum_ms = min;
                payload.maximum_ms = max;
            }
        }
        MkDelayMode::RandomRange => {
            payload.minimum_ms = parse(values[1])?;
            payload.maximum_ms = parse(values[2])?;
            if payload.minimum_ms > payload.maximum_ms {
                return Err("Minimum cannot exceed maximum.");
            }
            if let Ok(fixed) = parse(values[0]) {
                payload.fixed_ms = fixed;
            }
        }
    }
    Ok(payload)
}

const FILTER: usize = 0;
const NAME: usize = 1;
const FOLDER_NAME: usize = 2;
const OUTLINE_FILTER: usize = 6;
type FieldPair = (Entity<InputState>, InputTransferReceipt);

#[derive(Clone)]
struct DescriptionReceipt {
    macro_id: u64,
    epoch: Arc<()>,
}

impl DescriptionReceipt {
    fn is_current(&self, selected: Option<u64>, epoch: &Arc<()>) -> bool {
        selected == Some(self.macro_id) && Arc::ptr_eq(&self.epoch, epoch)
    }
}

#[derive(Clone, Copy)]
enum ManagerFocus {
    Input(usize),
    Description,
    PlaybackSlider,
    StepTable,
}

fn folder_choices(document: &MkMacroDocument) -> Vec<(Option<u64>, String)> {
    std::iter::once((None, "Unfiled".to_owned()))
        .chain(
            document
                .folders
                .iter()
                .map(|folder| (Some(folder.id), folder.name.clone())),
        )
        .collect()
}

fn folder_groups(document: &MkMacroDocument) -> Vec<(Option<u64>, String)> {
    document
        .folders
        .iter()
        .map(|folder| (Some(folder.id), folder.name.clone()))
        .chain(std::iter::once((None, "Unfiled".to_owned())))
        .collect()
}

fn macro_belongs_to_folder(
    document: &MkMacroDocument,
    item: &MkMacro,
    folder_id: Option<u64>,
) -> bool {
    match folder_id {
        Some(folder_id) => item.folder_id == Some(folder_id),
        None => {
            item.folder_id.is_none()
                || item
                    .folder_id
                    .is_some_and(|id| !document.folders.iter().any(|folder| folder.id == id))
        }
    }
}

fn macro_matches_query(item: &MkMacro, query: &str) -> bool {
    query.is_empty()
        || item.name.to_lowercase().contains(query)
        || item.description.to_lowercase().contains(query)
}

fn displayed_folder_name(document: &MkMacroDocument, item: &MkMacro) -> String {
    item.folder_id
        .and_then(|id| {
            document
                .folders
                .iter()
                .find(|folder| folder.id == id)
                .map(|folder| folder.name.clone())
        })
        .unwrap_or_else(|| "Unfiled".into())
}

fn displayed_folder_id(document: &MkMacroDocument, item: &MkMacro) -> Option<u64> {
    item.folder_id
        .filter(|id| document.folders.iter().any(|folder| folder.id == *id))
}

fn assign_macro_folder(
    document: &mut MkMacroDocument,
    macro_id: u64,
    folder_id: Option<u64>,
) -> bool {
    if folder_id.is_some_and(|id| !document.folders.iter().any(|folder| folder.id == id)) {
        return false;
    }
    let Some(item) = document.macros.iter_mut().find(|item| item.id == macro_id) else {
        return false;
    };
    item.folder_id = folder_id;
    true
}

fn assign_macro_description(document: &mut MkMacroDocument, macro_id: u64, value: &str) -> bool {
    let Some(item) = document.macros.iter_mut().find(|item| item.id == macro_id) else {
        return false;
    };
    item.description = value.to_owned();
    true
}

struct RefreshReceipt {
    epoch: Arc<()>,
    publication: Arc<MkMacroDocument>,
}

impl RefreshReceipt {
    fn is_current(&self, epoch: &Arc<()>, publication: &Arc<MkMacroDocument>) -> bool {
        Arc::ptr_eq(epoch, &self.epoch) && Arc::ptr_eq(publication, &self.publication)
    }
}

struct Transfer {
    source: utility_mount::MountReceipt,
    prepared: Option<(
        utility_mount::MountReceipt,
        Vec<FieldPair>,
        Entity<TextareaState>,
        TextareaTransferReceipt,
    )>,
}

pub(super) struct RecordingPreviewSource {
    document: MkMacroDocument,
    pair: Arc<multi_launcher::mkmacro::PlaybackRecorderPair>,
    manager_mount: utility_mount::MountReceipt,
    draft_revision: Arc<()>,
    target: RecordingTarget,
    target_generation: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Child {
    None,
    Catalog,
    Editor { editor: u64, step: Option<u64> },
}

impl Child {
    fn after_dismissal(self, catalog_retained: bool) -> Self {
        match self {
            Self::Editor { .. } if catalog_retained => Self::Catalog,
            _ => Self::None,
        }
    }
}

fn close_prompt_can_save(child: Child, valid: bool) -> bool {
    valid && !matches!(child, Child::Editor { .. })
}

fn close_prompt_current(prompt: bool, shown: &Arc<()>, current: &Arc<()>) -> bool {
    prompt && Arc::ptr_eq(shown, current)
}

#[derive(Clone)]
struct CloseEditorReturn {
    manager: WeakEntity<Manager>,
    pane: WeakEntity<children::Pane>,
    manager_mount: utility_mount::MountReceipt,
    pane_mount: utility_mount::MountReceipt,
    child: Child,
    epoch: Arc<()>,
    prompt_epoch: Arc<()>,
}

impl CloseEditorReturn {
    fn manager_current(&self, manager: &Manager) -> bool {
        manager.open
            && !manager.close_prompt
            && !manager.rehosting
            && !manager.fenced()
            && self.manager_mount.matches(&manager.mount)
            && self.child == manager.child
            && Arc::ptr_eq(&self.epoch, &manager.child_dispatch_epoch)
            && Arc::ptr_eq(&self.prompt_epoch, &manager.close_prompt_epoch)
    }

    fn current(&self, root: &RootWindow, cx: &App) -> bool {
        let (Some(manager), Some(pane)) = (self.manager.upgrade(), self.pane.upgrade()) else {
            return false;
        };
        root.mkmacro.as_ref().is_some_and(|current| current.entity_id() == manager.entity_id())
            && self.manager_current(manager.read(cx))
            && manager.read(cx).action_editor.as_ref().is_some_and(|current| current.entity_id() == pane.entity_id())
            && root.mkmacro_child(EDITOR_KEY, cx).is_some_and(|current| current.entity_id() == pane.entity_id())
            && self.pane_mount.matches(&pane.read(cx).receipt())
            && !pane.read(cx).rehosting()
            && pane.read(cx).scope_current(cx)
    }
}

pub(super) struct Manager {
    pub(super) root: WeakEntity<RootWindow>,
    playback_lifetime: playback::Lifetime,
    recording_controls: recording_controls::State,
    admission: Arc<RestartAdmission>,
    pub(super) host: AnyWindowHandle,
    native: Option<NativeWindow>,
    field_host: WindowId,
    owner: utility_mount::MountOwner,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) open: bool,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    pub(super) geometry_error: Option<String>,
    pub(super) presentation_error: Option<String>,
    store: Option<Arc<MkMacroStore>>,
    baseline: Option<MkMacroAuthoringBaseline>,
    observed: Option<Arc<MkMacroDocument>>,
    refresh_epoch: Arc<()>,
    description_epoch: Arc<()>,
    draft: diagnostics::Draft,
    diagnostics: diagnostics::Diagnostics,
    selected: Option<u64>,
    description: Entity<TextareaState>,
    description_subscription: Option<Subscription>,
    property_presentation: properties_presentation::Presentation,
    signature_editor: signature_editor::Editor,
    runtime_inspector_open: bool,
    runtime_inspector_show_internal: bool,
    runtime_inspector_builtins_open: bool,
    runtime_inspector_scroll: ScrollHandle,
    debug_menu_epoch: Rc<Cell<u64>>,
    playback_properties: playback_properties::Properties,
    playback_hotkey: Option<playback_hotkey::Editor>,
    invocation_parameters: Option<invocation_parameters::Prompt>,
    package_panel: Option<packages::Panel>,
    child: Child,
    close_prompt: bool,
    close_prompt_epoch: Arc<()>,
    authoring_confirmation: Option<Arc<authoring::AuthoringConfirmation>>,
    delete_trigger_focus: FocusHandle,
    delete_confirm_focus: FocusHandle,
    delete_cancel_focus: FocusHandle,
    run_focus: FocusHandle,
    stop_focus: FocusHandle,
    next_editor: u64,
    ordinary_insert: Option<repeat_authoring::OrdinaryInsert>,
    catalog: Option<Entity<children::Pane>>,
    catalog_query: String,
    child_dispatch_epoch: Arc<()>,
    action_editor: Option<Entity<children::Pane>>,
    recording_review: Option<Entity<recording_review::Pane>>,
    queued_recording_reviews: std::collections::VecDeque<multi_launcher::mkmacro::RecordingReviewSession>,
    current_recording_review_epoch: Option<u64>,
    status: Option<String>,
    pending: Option<Arc<()>>,
    fields: [Entity<InputState>; 7],
    outline: outline::Outline,
    folder_operation: Option<folders::Operation>,
    collapsed_folders: std::collections::BTreeSet<u64>,
    folder_confirm_focus: FocusHandle,
    folder_cancel_focus: FocusHandle,
    step_rows: std::collections::BTreeMap<(u64, u64), step_fields::Row>,
    step_selection: step_fields::Selection,
    step_clipboard: step_clipboard::Clipboard,
    step_selection_epoch: Arc<()>,
    step_reveal: Option<step_fields::RowReveal>,
    step_table_epoch: Arc<()>,
    step_drag: Option<step_fields::reorder::Session>,
    jump: jump::Paint,
    step_table_focus: FocusHandle,
    marker_menu: step_fields::marker_menu::State,
    subscriptions: Vec<Subscription>,
    focus: FocusHandle,
    resize: FocusHandle,
    prior_focus: Option<ManagerFocus>,
    transfer: Option<Transfer>,
    list_scroll: ScrollHandle,
    property_scroll: ScrollHandle,
    step_body_scroll: ScrollHandle,
    step_folds: step_folding::Folds,
    find: step_search::Find,
}

impl Manager {
    pub(super) fn directory_loaded(&self) -> Result<bool, &'static str> {
        if self.pending.is_some() { Ok(false) }
        else if self.baseline.is_some() { Ok(true) }
        else { Err("The macro document could not be loaded.") }
    }

    /// Select a directory macro only while its published document still matches.
    pub(super) fn reveal_directory_macro(
        &mut self,
        id: u64,
        document: &MkMacroDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.authoring_unblocked(cx) || self.dirty(cx) {
            return Err("Save or discard the current macro draft first.");
        }
        if self.baseline.as_ref().is_none_or(|baseline| baseline.document().as_ref() != document)
            || self.draft.macros.iter().filter(|item| item.id == id).count() != 1
        {
            return Err("The macro changed after directory publication.");
        }
        self.select(Some(id), window, cx);
        self.property_presentation.reveal_activation();
        self.open_playback_hotkey(id, window, cx);
        cx.notify();
        Ok(())
    }

    fn new(
        root: WeakEntity<RootWindow>,
        playback_lifetime: playback::Lifetime,
        admission: Arc<RestartAdmission>,
        native: Option<NativeWindow>,
        property_presentation: properties_presentation::Presentation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let description = cx.new(|cx| TextareaState::new(window, cx).auto_grow(2, 10));
        let mut view = Self {
            root,
            playback_lifetime,
            recording_controls: recording_controls::State::default(),
            admission,
            host: window.window_handle(),
            native,
            field_host: window.window_handle().window_id(),
            mount: owner.attach(),
            owner,
            open: true,
            popout: false,
            rehosting: false,
            geometry_error: None,
            presentation_error: None,
            store: None,
            baseline: None,
            observed: None,
            refresh_epoch: Arc::new(()),
            description_epoch: Arc::new(()),
            draft: Default::default(),
            diagnostics: Default::default(),
            selected: None,
            description,
            description_subscription: None,
            property_presentation,
            signature_editor: Default::default(),
            runtime_inspector_open: false,
            runtime_inspector_show_internal: false,
            runtime_inspector_builtins_open: false,
            runtime_inspector_scroll: ScrollHandle::new(),
            debug_menu_epoch: Rc::new(Cell::new(0)),
            playback_properties: Default::default(),
            playback_hotkey: None,
            invocation_parameters: None,
            package_panel: None,
            child: Child::None,
            close_prompt: false,
            close_prompt_epoch: Arc::new(()),
            authoring_confirmation: None,
            delete_trigger_focus: cx.focus_handle(),
            delete_confirm_focus: cx.focus_handle(),
            delete_cancel_focus: cx.focus_handle(),
            run_focus: cx.focus_handle(),
            stop_focus: cx.focus_handle(),
            next_editor: 0,
            ordinary_insert: None,
            catalog: None,
            catalog_query: String::new(),
            child_dispatch_epoch: Arc::new(()),
            action_editor: None,
            recording_review: None,
            queued_recording_reviews: std::collections::VecDeque::new(),
            current_recording_review_epoch: None,
            status: None,
            pending: None,
            fields: std::array::from_fn(|index| cx.new(|cx| {
                let state = InputState::new(window, cx);
                if index == OUTLINE_FILTER { state.placeholder("Filter outline") } else { state }
            })),
            outline: Default::default(),
            folder_operation: None,
            collapsed_folders: Default::default(),
            folder_confirm_focus: cx.focus_handle(),
            folder_cancel_focus: cx.focus_handle(),
            step_rows: Default::default(),
            step_selection: Default::default(),
            step_clipboard: Default::default(),
            step_selection_epoch: Arc::new(()),
            step_reveal: None,
            step_table_epoch: Arc::new(()),
            step_drag: None,
            jump: jump::Paint::default(),
            step_table_focus: cx.focus_handle(),
            marker_menu: Default::default(),
            subscriptions: Vec::new(),
            focus: cx.focus_handle(),
            resize: cx.focus_handle(),
            prior_focus: None,
            transfer: None,
            list_scroll: ScrollHandle::new(),
            property_scroll: ScrollHandle::new(),
            step_body_scroll: ScrollHandle::new(),
            step_folds: Default::default(),
            find: Default::default(),
        };
        view.watch(cx);
        view
    }

    fn watch(&mut self, cx: &mut Context<Self>) {
        self.subscriptions = self
            .fields
            .iter()
            .enumerate()
            .map(|(index, field)| {
                cx.observe(field, move |view, field, cx| {
                    if index == NAME && view.authoring_unblocked(cx) {
                        let value = field.read(cx).value().to_string();
                        if view.selected().is_some_and(|item| item.name != value)
                            && let Some(item) = view.selected_mut()
                        {
                            item.name = value;
                        }
                    }
                    cx.notify();
                })
            })
            .collect();
        self.watch_description(cx);
    }

    fn watch_description(&mut self, cx: &mut Context<Self>) {
        self.description_subscription = None;
        let Some(macro_id) = self.selected else {
            return;
        };
        let receipt = DescriptionReceipt {
            macro_id,
            epoch: self.description_epoch.clone(),
        };
        self.description_subscription =
            Some(cx.observe(&self.description, move |view, field, cx| {
                if view.description.entity_id() != field.entity_id()
                    || !receipt.is_current(view.selected, &view.description_epoch)
                    || !view.authoring_unblocked(cx)
                {
                    return;
                }
                let description = field.read(cx).value().to_string();
                if view.selected().is_some_and(|item| item.description != description)
                    && assign_macro_description(&mut view.draft, receipt.macro_id, &description)
                {
                    cx.notify();
                }
            }));
    }

    fn sync_description_draft(&mut self, cx: &App) {
        if !self.authoring_unblocked(cx) {
            return;
        }
        self.sync_description_draft_value(cx);
    }

    fn sync_description_draft_value(&mut self, cx: &App) {
        let Some(macro_id) = self.selected else {
            return;
        };
        let description = self.description.read(cx).value().to_string();
        if self.selected().is_some_and(|item| item.description != description) {
            let _ = assign_macro_description(&mut self.draft, macro_id, &description);
        }
    }

    pub(super) fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.popout == popout && self.host.window_id() == id && self.mount.is_current()
    }

    fn live(&self, receipt: &utility_mount::MountReceipt, window: &Window) -> bool {
        !self.admission.is_fenced()
            && !self.rehosting
            && receipt.matches(&self.mount)
            && self.mounted(window.window_handle().window_id(), self.popout)
    }

    pub(super) fn dirty(&self, cx: &App) -> bool {
        self.has_pending_numeric_text()
            || self.signature_editor.invalid(cx)
            || self.pending_playback_value(cx)
            || self.selected().is_some_and(|item| {
                item.description != self.description.read(cx).value().to_string()
            })
            || self
                .baseline
                .as_ref()
                .is_some_and(|baseline| baseline.document().as_ref() != &*self.draft)
    }

    pub(super) fn busy(&self) -> bool {
        self.pending.is_some() || self.rehosting || self.recording_controls.busy()
            || self.invocation_parameters.is_some()
    }

    pub(super) fn has_recording_review(&self) -> bool {
        self.current_recording_review_epoch.is_some() || !self.queued_recording_reviews.is_empty()
    }

    pub(super) fn has_recording_review_pane(&self) -> bool {
        self.recording_review.is_some()
    }

    fn recording_review_depends_on_manager_host(&self, cx: &App) -> bool {
        self.popout
            && self.recording_review.as_ref().is_some_and(|pane| {
                let pane = pane.read(cx);
                !pane.popout && pane.host.window_id() == self.host.window_id()
            })
    }

    fn install_recording_review(
        &mut self,
        session: multi_launcher::mkmacro::RecordingReviewSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let epoch = session.epoch();
        self.current_recording_review_epoch = Some(epoch);
        let manager_mount = self.mount.clone();
        let manager_host = self.host.window_id();
        let manager_popout = self.popout;
        if let Some(pane) = self.recording_review.as_ref().cloned() {
            pane.update(cx, |pane, cx| pane.set_session(Some(session), cx));
            let pane_mount = pane.read(cx).receipt();
            let root = self.root.clone();
            window.defer(cx, move |window, app| {
                let _ = root.update(app, |root, cx| root.open_mkmacro_recording_review(
                    &pane,
                    epoch,
                    &manager_mount,
                    &pane_mount,
                    manager_host,
                    manager_popout,
                    true,
                    window,
                    cx,
                ));
            });
            return;
        }
        let manager = cx.entity().downgrade();
        let root = self.root.clone();
        let admission = self.admission.clone();
        let pane = cx.new(|cx| recording_review::Pane::new(manager, root, session, admission, window, cx));
        self.recording_review = Some(pane.clone());
        let pane_mount = pane.read(cx).receipt();
        let root = self.root.clone();
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| root.open_mkmacro_recording_review(
                &pane,
                epoch,
                &manager_mount,
                &pane_mount,
                manager_host,
                manager_popout,
                true,
                window,
                cx,
            ));
        });
    }

    pub(super) fn drain_pending_recordings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open
            || self.admission.is_fenced()
            || self.rehosting
            || (!self.popout
                && self.baseline.is_none()
                && self.pending.is_some()
                && self
                    .root
                    .upgrade()
                    .is_some_and(|root| root.read(cx).mkmacro_prefers_popout()))
            || !self.mounted(window.window_handle().window_id(), self.popout)
        {
            return;
        }
        let results = multi_launcher::mkmacro::runtime::take_pending_recordings();
        if results.is_empty() {
            return;
        }
        for result in results {
            let mut session = multi_launcher::mkmacro::RecordingReviewSession::new(result);
            if session.assign_epoch(recording_review::next_epoch()) {
                self.queued_recording_reviews.push_back(session);
            }
        }
        if self.current_recording_review_epoch.is_none()
            && let Some(session) = self.queued_recording_reviews.pop_front()
        {
            self.install_recording_review(session, window, cx);
        }
        cx.notify();
    }

    pub(super) fn open_recording_review(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drain_pending_recordings(window, cx);
        if let Some(pane) = self.recording_review.as_ref().cloned() {
            let Some(epoch) = pane.read(cx).session_epoch() else { return; };
            let manager_mount = self.mount.clone();
            let pane_mount = pane.read(cx).receipt();
            let manager_host = self.host.window_id();
            let manager_popout = self.popout;
            let root = self.root.clone();
            window.defer(cx, move |window, app| {
                let _ = root.update(app, |root, cx| root.open_mkmacro_recording_review(
                    &pane,
                    epoch,
                    &manager_mount,
                    &pane_mount,
                    manager_host,
                    manager_popout,
                    false,
                    window,
                    cx,
                ));
            });
        }
    }

    pub(super) fn cancel_recording_review(
        &mut self,
        pane: EntityId,
        epoch: u64,
    ) -> Option<Option<multi_launcher::mkmacro::RecordingReviewSession>> {
        if !self.recording_review.as_ref().is_some_and(|current| current.entity_id() == pane)
            || self.current_recording_review_epoch != Some(epoch)
        {
            return None;
        }
        let next = self.queued_recording_reviews.pop_front();
        self.current_recording_review_epoch = next.as_ref().map(|session| session.epoch());
        Some(next)
    }

    fn recording_review_owner_current(&self, pane: EntityId, epoch: u64) -> bool {
        self.open
            && self.current_recording_review_epoch == Some(epoch)
            && self
                .recording_review
                .as_ref()
                .is_some_and(|current| current.entity_id() == pane)
    }

    pub(super) fn recording_review_presentation_current(
        &self,
        pane: &Entity<recording_review::Pane>,
        epoch: u64,
        manager_mount: &utility_mount::MountReceipt,
        pane_mount: &utility_mount::MountReceipt,
        manager_host: WindowId,
        manager_popout: bool,
        native: Option<NativeWindow>,
        cx: &App,
    ) -> bool {
        self.recording_review_owner_current(pane.entity_id(), epoch)
            && self.popout == manager_popout
            && !self.rehosting
            && self.mounted(manager_host, manager_popout)
            && self.host.window_id() == manager_host
            && self.mount.matches(manager_mount)
            && manager_mount.is_current()
            && (!manager_popout || self.native == native)
            && self.recording_review.as_ref().is_some_and(|current| {
                current.entity_id() == pane.entity_id()
                    && {
                        let state = current.read(cx);
                        state.receipt().matches(pane_mount)
                            && state.open()
                            && !state.rehosting()
                            && state.session_epoch() == Some(epoch)
                    }
            })
    }

    pub(super) fn recording_review_transfer_owner_current(
        &self,
        pane_mount: &utility_mount::MountReceipt,
        epoch: u64,
        cx: &App,
    ) -> bool {
        self.open
            && self.mount.is_current()
            && self.recording_review.as_ref().is_some_and(|pane| {
                self.recording_review_owner_current(pane.entity_id(), epoch)
                    && {
                        let state = pane.read(cx);
                        state.receipt().matches(pane_mount)
                            && state.open()
                            && state.session_epoch() == Some(epoch)
                    }
            })
    }

    pub(super) fn recording_review_manager_host_current(
        &self,
        pane_mount: &utility_mount::MountReceipt,
        epoch: u64,
        host: WindowId,
        native: NativeWindow,
        require_pane_attached: bool,
        cx: &App,
    ) -> bool {
        self.recording_review_transfer_owner_current(pane_mount, epoch, cx)
            && !self.rehosting
            && self.mounted(host, self.popout)
            && self.host.window_id() == host
            && self.native == Some(native)
            && (!require_pane_attached
                || self.recording_review.as_ref().is_some_and(|pane| pane.read(cx).mounted(host, false)))
    }

    pub(super) fn recording_target_status(
        &self,
        pane: EntityId,
        epoch: u64,
        target: RecordingTarget,
    ) -> Option<Result<(), RecordingInsertError>> {
        self.recording_review_owner_current(pane, epoch)
            .then(|| self.draft.recording_target_status(target))
    }

    pub(super) fn recording_target_choices(
        &self,
        pane: EntityId,
        epoch: u64,
    ) -> Option<Vec<(u64, u64, String)>> {
        if !self.recording_review_owner_current(pane, epoch) {
            return None;
        }
        Some(self.draft.recording_target_choices())
    }

    pub(super) fn recording_preview_available(
        &self,
        pane: EntityId,
        epoch: u64,
        pane_mount: &utility_mount::MountReceipt,
        target: RecordingTarget,
        cx: &App,
    ) -> bool {
        self.recording_review_owner_current(pane, epoch)
            && self.mount.is_current()
            && pane_mount.is_current()
            && !self.busy()
            && !self.fenced()
            && !self.close_prompt
            && self.authoring_confirmation.is_none()
            && self.folder_operation.is_none()
            && !matches!(self.child, Child::Editor { .. })
            && self.baseline.is_some()
            && self.store.is_some()
            && target.macro_generation.is_some()
            && self.draft.macro_generation(target.macro_id) == target.macro_generation
            && !self.preserves_numeric_text(cx)
            && !self.pending_playback_value(cx)
    }

    pub(super) fn recording_preview_runtime(
        &self,
        pane: EntityId,
        epoch: u64,
        pane_mount: &utility_mount::MountReceipt,
    ) -> Option<Arc<multi_launcher::mkmacro::PlaybackRecorderPair>> {
        (self.recording_review_owner_current(pane, epoch)
            && self.mount.is_current()
            && pane_mount.is_current())
            .then(|| self.playback_lifetime.get().cloned())
            .flatten()
    }

    pub(super) fn recording_preview_source(
        &self,
        pane: EntityId,
        epoch: u64,
        pane_mount: &utility_mount::MountReceipt,
        target: RecordingTarget,
        plan: &RecordingPlan,
        cx: &App,
    ) -> Option<Result<RecordingPreviewSource, RecordingInsertError>> {
        if !self.recording_preview_available(pane, epoch, pane_mount, target, cx) {
            return None;
        }
        let Some(store) = self.store.as_ref().cloned() else {
            return None;
        };
        Some(self.draft.recording_preview_document(target, plan).map(|document| {
            RecordingPreviewSource {
                document,
                pair: playback::runtime_for_store(&self.playback_lifetime, store),
                manager_mount: self.mount.clone(),
                draft_revision: self.draft.revision().clone(),
                target,
                target_generation: self.draft.macro_generation(target.macro_id),
            }
        }))
    }

    pub(super) fn recording_preview_source_current(
        &self,
        pane: EntityId,
        epoch: u64,
        pane_mount: &utility_mount::MountReceipt,
        source: &RecordingPreviewSource,
        cx: &App,
    ) -> bool {
        self.recording_preview_available(pane, epoch, pane_mount, source.target, cx)
            && self.mount.matches(&source.manager_mount)
            && source.manager_mount.is_current()
            && Arc::ptr_eq(self.draft.revision(), &source.draft_revision)
            && self.draft.macro_generation(source.target.macro_id) == source.target_generation
            && source.target.macro_generation == source.target_generation
            && self.playback_lifetime.get().is_some_and(|pair| {
                Arc::ptr_eq(pair, &source.pair)
            })
    }

    pub(super) fn apply_recording_review(
        &mut self,
        pane: EntityId,
        epoch: u64,
        target: RecordingTarget,
        plan: RecordingPlan,
        cx: &mut Context<Self>,
    ) -> Option<Result<Option<multi_launcher::mkmacro::RecordingReviewSession>, RecordingInsertError>> {
        if !self.recording_review_owner_current(pane, epoch) {
            return None;
        }
        if !self.authoring_unblocked(cx)
            || self.baseline.is_none()
            || self.store.is_none()
            || self.preserves_numeric_text(cx)
            || self.pending_playback_value(cx)
            || !self.rows_valid(cx)
        {
            self.status = Some("Finish or close the current macro edit before applying this recording.".into());
            cx.notify();
            return None;
        }

        let inserted = match self.draft.apply_recording_plan(target, &plan) {
            Ok(inserted) => inserted,
            Err(error) => {
                self.status = Some(error.to_string());
                cx.notify();
                return Some(Err(error));
            }
        };
        self.step_table_epoch = Arc::new(());
        if self.selected == Some(target.macro_id) {
            self.step_selection.replace(inserted);
            self.step_selection_epoch = Arc::new(());
            self.step_reveal = None;
        }
        self.defer_recording_review_rows_sync(cx);
        self.status = None;
        let next = self.queued_recording_reviews.pop_front();
        self.current_recording_review_epoch = next.as_ref().map(|session| session.epoch());
        cx.notify();
        Some(Ok(next))
    }

    pub(super) fn can_undo_recording_insert(&self) -> bool {
        self.draft.recording_insert_can_undo()
    }

    pub(super) fn can_redo_recording_insert(&self) -> bool {
        self.draft.recording_insert_can_redo()
    }

    fn defer_recording_review_rows_sync(&self, cx: &mut Context<Self>) {
        let host = self.host;
        let mount = self.mount.clone();
        cx.spawn(async move |manager, cx| {
            let Some(entity) = manager.upgrade() else {
                return;
            };
            let _ = update_kit_window_content(host, &entity, cx, |view, window, cx| {
                if view.live(&mount, window) {
                    view.sync_step_rows(window, cx);
                }
            });
        })
        .detach();
    }

    pub(super) fn undo_recording_insert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history_recording_insert(false, window, cx);
    }

    pub(super) fn redo_recording_insert(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.history_recording_insert(true, window, cx);
    }

    fn history_recording_insert(&mut self, redo: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.attached_annotation_blocks_manager(cx) {
            return;
        }
        let result = if redo {
            self.draft.redo_recording_insert()
        } else {
            self.draft.undo_recording_insert()
        };
        match result {
            Ok(()) => {
                self.step_selection.clear();
                self.step_selection_epoch = Arc::new(());
                self.step_table_epoch = Arc::new(());
                self.step_reveal = None;
                self.status = None;
                self.sync_step_rows(window, cx);
            }
            Err(error) => self.status = Some(error.to_string()),
        }
        cx.notify();
    }

    pub(super) fn dismiss_empty_recording_review(&mut self, pane: EntityId) -> bool {
        if self.recording_review.as_ref().is_none_or(|current| current.entity_id() != pane)
            || self.has_recording_review()
        {
            return false;
        }
        self.recording_review = None;
        self.current_recording_review_epoch = None;
        true
    }

    pub(super) fn retire_recording_review_pane(&mut self, pane: EntityId) -> bool {
        self.dismiss_empty_recording_review(pane)
    }

    pub(super) fn blocks_root_close(&self, cx: &App) -> bool {
        self.open
            && (self.has_recording_review_pane()
                || self.busy()
                || playback::playback_blocks_shutdown(&self.playback_lifetime)
                || playback::recorder_blocks_playback(&self.playback_lifetime)
                || self.dirty(cx)
                || self.preserves_numeric_text(cx)
                || self.authoring_confirmation.is_some()
                || self.folder_operation.is_some()
                || self.playback_hotkey.is_some()
                || matches!(self.child, Child::Editor { .. }))
    }

    pub(super) fn fenced(&self) -> bool {
        self.admission.is_fenced()
    }

    fn selected(&self) -> Option<&MkMacro> {
        self.draft
            .macros
            .iter()
            .find(|item| Some(item.id) == self.selected)
    }

    fn selected_mut(&mut self) -> Option<&mut MkMacro> {
        self.draft
            .macros
            .iter_mut()
            .find(|item| Some(item.id) == self.selected)
    }

    fn select(&mut self, id: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let selected = id.filter(|id| self.draft.macros.iter().any(|item| item.id == *id));
        if self.selected != selected {
            self.marker_menu.dismiss();
            self.prior_focus = None;
            self.step_selection.clear();
            self.step_selection_epoch = Arc::new(());
            self.step_table_epoch = Arc::new(());
            self.step_reveal = None;
            self.step_body_scroll.set_offset(point(px(0.), px(0.)));
        }
        self.selected = selected;
        self.description_epoch = Arc::new(());
        self.watch_description(cx);
        self.install_playback_properties(true, window, cx);
        self.install_signature_editor(window, cx);
        let name = self
            .selected()
            .map(|item| item.name.clone())
            .unwrap_or_default();
        let description = self
            .selected()
            .map(|item| item.description.clone())
            .unwrap_or_default();
        self.fields[NAME].update(cx, |field, cx| field.set_value(name, window, cx));
        self.description
            .update(cx, |field, cx| field.set_value(description, window, cx));
        cx.notify();
    }

    pub(super) fn focus_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.field_host != window.window_handle().window_id() {
            self.focus.focus(window, cx);
            return;
        }
        if let Some(focus) = self.prior_focus.take() {
            match focus {
                ManagerFocus::Input(index) => {
                    if let Some(field) = self.manager_inputs().get(index) {
                        field.focus_handle(cx).focus(window, cx);
                    }
                }
                ManagerFocus::Description => {
                    self.description.focus_handle(cx).focus(window, cx);
                }
                ManagerFocus::PlaybackSlider => {
                    if let Some(focus) = &self.playback_properties.slider_focus {
                        focus.focus(window, cx);
                    }
                }
                ManagerFocus::StepTable if !self.step_selection.ids.is_empty() => {
                    self.step_table_focus.focus(window, cx);
                }
                ManagerFocus::StepTable => self.focus.focus(window, cx),
            }
        } else if !self.focus_is_exact(window, cx) {
            self.focus.focus(window, cx);
        }
    }

    fn focus_is_exact(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window)
            || self.signature_editor.owns_focus(window, cx)
            || self.focus.contains_focused(window, cx)
            || self.marker_menu.owns_focus(window, cx)
            || self
                .fields
                .iter()
                .chain(self.step_rows.values().flat_map(|row| row.fields.iter()))
                .any(|field| field.focus_handle(cx).is_focused(window))
            || self.description.focus_handle(cx).is_focused(window)
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.mounted(window.window_handle().window_id(), self.popout)
            && (self.focus_is_exact(window, cx) || self.resize.is_focused(window))
    }

    pub(super) fn replace_mount(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        cx: &mut Context<Self>,
    ) {
        self.marker_menu.dismiss();
        self.host = host;
        self.native = native;
        let previous = std::mem::replace(&mut self.mount, self.owner.attach());
        // A failed transfer can restore the original fields under a new mount
        // without committing new inputs. Rebind before accepting edits there.
        if self.field_host == host.window_id() {
            self.rebind_signature_fields(cx);
        }
        self.find.rebind_geometry_parent(&previous, &self.mount, cx);
        self.rebind_annotation_geometry(&previous, cx);
    }

    pub(super) fn retire(&mut self) {
        self.playback_lifetime.shortcuts.disarm(&self.mount);
        self.open = false;
        self.authoring_confirmation = None;
        self.folder_operation = None;
        self.package_panel = None;
        self.marker_menu.dismiss();
        self.recording_controls.retire_record_options();
        self.playback_hotkey = None;
        self.owner.retire();
    }

    pub(super) fn allow_close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.package_panel.is_some() {
            self.status = Some("Close MkMacro Reuse before closing the editor.".into());
            cx.notify();
            return false;
        }
        if self.busy()
            || self.fenced()
            || self.children_moving(cx)
            || self.authoring_confirmation.is_some()
            || self.folder_operation.is_some()
        {
            return false;
        }
        if self.has_recording_review_pane() {
            self.status = Some("Close Recording Review explicitly before closing Mouse/Keyboard Macros.".into());
            cx.notify();
            return false;
        }
        if playback::recorder_blocks_playback(&self.playback_lifetime) {
            self.status = Some("Stop recording and resolve its Review session before closing Mouse/Keyboard Macros.".into());
            cx.notify();
            return false;
        }
        if playback::playback_blocks_shutdown(&self.playback_lifetime) {
            self.status = Some("Stop macro playback before closing Mouse/Keyboard Macros.".into());
            cx.notify();
            return false;
        }
        match multi_launcher::mkmacro::runtime::frontend_restart_review_blocker() {
            Ok(None) => {}
            Ok(Some(reason)) => {
                self.status = Some(format!("Resolve the Recording Review state before closing: {reason}."));
                cx.notify();
                return false;
            }
            Err(error) => {
                self.status = Some(format!("Could not check Recording Review before closing: {error}"));
                cx.notify();
                return false;
            }
        }
        if self.dirty(cx)
            || self.preserves_numeric_text(cx)
            || matches!(self.child, Child::Editor { .. })
        {
            if !self.close_prompt {
                self.close_prompt_epoch = Arc::new(());
            }
            self.close_prompt = true;
            // Native close requests have no Window argument. Put focus in the
            // manager so its close prompt receives Escape even after a child
            // window was the last focused editor.
            let manager = cx.weak_entity();
            let host = self.host;
            let native = self.native;
            let mount = self.mount.clone();
            let epoch = self.close_prompt_epoch.clone();
            cx.defer(move |app| {
                let Some(manager) = manager.upgrade() else { return; };
                let _ = update_kit_window_content(host, &manager, app, |view, window, cx| {
                    if view.live(&mount, window)
                        && close_prompt_current(view.close_prompt, &epoch, &view.close_prompt_epoch)
                        && window.is_window_active()
                        && !window.has_active_dialog(cx)
                        && !window.has_active_prompt()
                        && native.is_none_or(|native| {
                            checked_native_window(window) == Ok(Some(native))
                                && current_foreground_identity() == Some(native.identity)
                        })
                    {
                        view.focus.focus(window, cx);
                    }
                });
            });
            cx.notify();
            return false;
        }
        self.retire_find(cx);
        true
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.invocation_parameters.take().is_some() {
            cx.notify();
            return;
        }
        if self.playback_hotkey.is_some() {
            self.cancel_playback_hotkey(cx);
            return;
        }
        if self.allow_close(cx) {
            self.finish_close(window, cx);
        }
    }

    fn close_prompt_interaction_current(&self, window: &mut Window, cx: &mut App) -> bool {
        let contexts = window.context_stack();
        self.close_prompt
            && self.live(&self.mount, window)
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
            && !context_stack_has_primary(&contexts, "PopupMenu")
            && !context_stack_has_primary(&contexts, "Dialog")
            && !context_stack_has_primary(&contexts, "AlertDialog")
            && self.native.is_none_or(|native| {
                checked_native_window(window) == Ok(Some(native))
                    && current_foreground_identity() == Some(native.identity)
            })
    }

    fn cancel_close_prompt(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.close_prompt_interaction_current(window, cx) {
            return;
        }
        self.close_prompt = false;
        cx.notify();
        if !matches!(self.child, Child::Editor { .. }) {
            return;
        }
        let Some(pane) = self.action_editor.as_ref() else { return; };
        let request = CloseEditorReturn {
            manager: cx.weak_entity(),
            pane: pane.downgrade(),
            manager_mount: self.mount.clone(),
            pane_mount: pane.read(cx).receipt(),
            child: self.child,
            epoch: self.child_dispatch_epoch.clone(),
            prompt_epoch: self.close_prompt_epoch.clone(),
        };
        // The prompt's Cancel button disappears on the next render. Keep a
        // mounted source focus until the editor handoff has been checked.
        self.focus.focus(window, cx);
        let focus = window.focused(cx);
        let native = checked_native_window(window).ok().flatten();
        let root = self.root.clone();
        window.defer(cx, move |window, app| {
            // A later click, modal or foreground change owns focus now.
            if !window.is_window_active()
                || focus.is_none()
                || window.focused(app) != focus
                || window.has_active_dialog(app)
                || window.has_active_prompt()
                || context_stack_has_primary(&window.context_stack(), "PopupMenu")
                || checked_native_window(window).ok().flatten() != native
                || native.is_some_and(|native| current_foreground_identity() != Some(native.identity))
            {
                return;
            }
            let _ = root.update(app, |root, cx| {
                root.restore_mkmacro_editor_after_close_cancel(request, native, window, cx);
            });
        });
    }

    fn finish_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_children(cx);
        if self.popout {
            let _ = self
                .root
                .update(cx, |root, cx| root.drain_mkmacro_geometry(cx, true));
            self.retire();
            window.remove_window();
        } else {
            self.retire();
            let _ = self.root.update(cx, |root, cx| {
                root.floating_workspace.unmount(FLOATING_KEY);
                root.query.focus_handle(cx).focus(window, cx);
                cx.notify();
            });
        }
        cx.notify();
    }

    fn load(
        &mut self,
        directory: PathBuf,
        inbox: Option<inbox::Request>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let operation = Arc::new(());
        self.pending = Some(operation.clone());
        let mount = self.mount.clone();
        let host = self.host;
        let source = self.playback_lifetime.source.clone();
        cx.spawn(async move |view, cx| {
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    let store = source.open(directory)?;
                    let baseline = store.authoring_baseline()?;
                    Ok::<_, anyhow::Error>((store, baseline))
                })
                .await;
            let Some(entity) = view.upgrade() else {
                return;
            };
            let ready = entity.update(cx, |view, cx| {
                if !view
                    .pending
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(&operation, pending))
                {
                    return false;
                }
                view.pending = None;
                let ready = loaded.is_ok();
                match loaded {
                    Ok((store, baseline)) => {
                        view.store = Some(store.clone());
                        view.observed = Some(store.snapshot());
                        view.draft.replace(baseline.document().as_ref().clone());
                        view.mark_record_options_sync();
                        view.step_table_epoch = Arc::new(());
                        view.baseline = Some(baseline);
                        view.status = None;
                    }
                    Err(error) => view.status = Some(error.to_string()),
                }
                cx.notify();
                ready
            });
            if ready {
                let _ = update_kit_window_content(host, &entity, cx, |view, window, cx| {
                    if !view.live(&mount, window) {
                        return;
                    }
                    view.observe_store(cx);
                    if let Some(request) = inbox.as_ref() {
                        if !view.finish_inbox_open(request, window, cx) {
                            view.select(None, window, cx);
                            return;
                        }
                    } else {
                        view.select(view.selected, window, cx);
                    }
                    if view
                        .root
                        .upgrade()
                        .is_some_and(|root| root.read(cx).mkmacro_prefers_popout())
                    {
                        view.request_rehost(window, cx);
                    }
                });
            }
            drop(permit);
        })
        .detach();
        self.focus_host(window, cx);
    }

    fn observe_store(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                let Some((store, host, mount, epoch)) = view
                    .update(cx, |view, _| {
                        if !view.open {
                            return None;
                        }
                        Some((
                            view.store.clone()?,
                            view.host,
                            view.mount.clone(),
                            view.refresh_epoch.clone(),
                        ))
                    })
                    .ok()
                    .flatten()
                else {
                    return;
                };
                let current = store.snapshot();
                let check = view
                    .update(cx, |view, _| {
                        !view.busy()
                            && view
                                .observed
                                .as_ref()
                                .is_some_and(|old| !Arc::ptr_eq(old, &current))
                    })
                    .unwrap_or(false);
                if !check {
                    continue;
                }
                let receipt = RefreshReceipt {
                    epoch,
                    publication: current,
                };
                let fresh = cx
                    .background_executor()
                    .spawn(async move { store.authoring_baseline() })
                    .await;
                let Some(entity) = view.upgrade() else {
                    return;
                };
                let _ = update_kit_window_content(host, &entity, cx, |view, window, cx| {
                    if !view.live(&mount, window)
                        || view.busy()
                        || !view.store.as_ref().is_some_and(|store| {
                            receipt.is_current(&view.refresh_epoch, &store.snapshot())
                        })
                    {
                        return;
                    }
                    view.observed = Some(receipt.publication);
                    match fresh {
                        Ok(fresh) if view.baseline.as_ref().is_some_and(|baseline| {
                            baseline.same_persisted_version(&fresh)
                        }) => {}
                        Ok(fresh)
                            if !view.dirty(cx)
                                && !view.preserves_numeric_text(cx)
                                && view.child == Child::None
                                && view.authoring_confirmation.is_none()
                                && view.baseline.as_ref().is_some_and(|baseline| {
                                    baseline.document().as_ref() == fresh.document().as_ref()
                                }) =>
                        {
                            view.baseline = Some(fresh);
                        }
                        Ok(_)
                            if view.dirty(cx)
                                || view.preserves_numeric_text(cx)
                                || view.child != Child::None
                                || view.authoring_confirmation.is_some()
                                || view.folder_operation.is_some() =>
                        {
                            view.status = Some(
                                "The saved macro document changed. Your draft is still open."
                                    .into(),
                            );
                        }
                        Ok(fresh) => {
                            view.draft.replace(fresh.document().as_ref().clone());
                            view.mark_record_options_sync();
                            view.step_table_epoch = Arc::new(());
                            view.baseline = Some(fresh);
                            view.select(view.selected, window, cx);
                        }
                        Err(error) => view.status = Some(error.to_string()),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn save(
        &mut self,
        closing: bool,
        mut marker: Option<playback::MarkerPreflight>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if closing && matches!(self.child, Child::Editor { .. }) {
            return;
        }
        let marker_owns_pending = marker.as_ref().is_some_and(|request| {
            self.pending
                .as_ref()
                .is_some_and(|pending| Arc::ptr_eq(pending, &request.operation))
        });
        if (self.busy() && !marker_owns_pending)
            || self.fenced()
            || (!closing && self.child_blocks_manager(cx))
        {
            if let Some(request) = marker.as_ref() {
                self.fail_marker_preflight(
                    request,
                    "The macro editor changed before Save",
                    cx,
                );
            }
            return;
        }
        if marker_owns_pending {
            self.sync_description_draft_value(cx);
        } else {
            self.sync_description_draft(cx);
        }
        if self.signature_editor.invalid(cx) {
            let message = "Correct the signature default before saving.";
            if let Some(request) = marker.as_ref() {
                self.fail_marker_preflight(request, message, cx);
            } else {
                self.status = Some(message.into());
            }
            cx.notify();
            return;
        }
        if !self.settle_playback_values(window, cx) {
            if let Some(request) = marker.as_ref() {
                self.fail_marker_preflight(request, "Finish entering the playback value first", cx);
            }
            return;
        }
        let valid = if marker.is_some() {
            self.rows_valid(cx)
        } else {
            self.authoring_rows_valid(cx)
        };
        if !valid {
            if let Some(request) = marker.as_ref() {
                self.fail_marker_preflight(
                    request,
                    "Correct the invalid step settings before saving",
                    cx,
                );
            } else {
                self.status = Some("Correct the invalid step settings before saving.".into());
            }
            cx.notify();
            return;
        }
        let Some(store) = self.store.clone() else {
            if let Some(request) = marker.as_ref() {
                self.fail_marker_preflight(request, "The macro store is unavailable", cx);
            }
            return;
        };
        let Some(permit) = self.admission.admit() else {
            if let Some(request) = marker.as_ref() {
                self.fail_marker_preflight(request, "The macro editor is closing", cx);
            }
            return;
        };
        let Some(baseline) = self.baseline.take() else {
            if let Some(request) = marker.as_ref() {
                self.fail_marker_preflight(request, "The saved macro document is unavailable", cx);
            }
            return;
        };
        if let Some(request) = marker.as_mut() {
            request.revision = self.draft.revision().clone();
        }
        self.refresh_epoch = Arc::new(());
        let document = self.draft.clone();
        let mount = self.mount.clone();
        let host = self.host;
        let operation = marker
            .as_ref()
            .map_or_else(|| Arc::new(()), |request| request.operation.clone());
        self.pending = Some(operation.clone());
        cx.spawn(async move |view, cx| {
            let (baseline, result) = cx
                .background_executor()
                .spawn(async move {
                    let result = store.save_authoring(&baseline, document);
                    (baseline, result)
                })
                .await;
            let Some(entity) = view.upgrade() else {
                return;
            };
            let (committed, marker) = entity.update(cx, |view, cx| {
                if !view
                    .pending
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(&operation, pending))
                {
                    return (false, None);
                }
                let mut marker = marker;
                let had_marker = marker.is_some();
                let committed = result.is_ok();
                match result {
                    Ok(saved) => {
                        let canonical = saved.document().clone();
                        if saved.document().as_ref() != &*view.draft {
                            view.draft
                                .replace_preserving_step_instances(saved.document().as_ref().clone());
                        }
                        view.mark_record_options_sync();
                        view.step_table_epoch = Arc::new(());
                        view.observed = Some(saved.document().clone());
                        view.baseline = Some(saved);
                        if let Some(request) = marker.as_mut() {
                            request.canonical_document = Some(canonical.clone());
                            request.revision = view.draft.revision().clone();
                        }
                        if marker.is_some() {
                            view.pending = Some(operation.clone());
                            view.status = None;
                        } else {
                            view.pending = None;
                            if committed && !had_marker {
                                view.status = Some("Macro document saved.".into());
                            }
                        }
                        view.close_prompt = false;
                    }
                    Err(error) => {
                        view.pending = None;
                        view.baseline = Some(baseline);
                        view.status = Some(if had_marker {
                            format!("Command failed: {error}")
                        } else {
                            error.to_string()
                        });
                        if closing && !view.close_prompt {
                            view.close_prompt_epoch = Arc::new(());
                        }
                        view.close_prompt = closing;
                        marker = None;
                    }
                }
                cx.notify();
                (committed, marker)
            });
            if let Some(marker) = marker {
                let continuation = marker.clone();
                if let Some(canonical) = marker.canonical_document.clone() {
                    let delivered = update_kit_window_content(host, &entity, cx, |view, window, cx| {
                        let _ = view.continue_marker_save(marker, &canonical, window, cx);
                    });
                    if delivered.is_err() {
                        let _ = entity.update(cx, |view, cx| {
                            view.abandon_marker_preflight(
                                &continuation.operation,
                                &continuation.diagnostics_operation,
                                cx,
                            );
                        });
                    }
                } else {
                    let _ = entity.update(cx, |view, cx| {
                        view.fail_marker_preflight(
                            &continuation,
                            "Saved macro document receipt is unavailable",
                            cx,
                        );
                    });
                }
            }
            if committed && closing {
                let _ = update_kit_window_content(host, &entity, cx, |view, window, cx| {
                    if view.live(&mount, window)
                        && !view.busy()
                        && !view.dirty(cx)
                        && !matches!(view.child, Child::Editor { .. })
                    {
                        view.finish_close(window, cx);
                    }
                });
            }
            drop(permit);
        })
        .detach();
        cx.notify();
    }

    fn child_blocks_manager(&self, cx: &App) -> bool {
        if self.attached_annotation_blocks_manager(cx) {
            return true;
        }
        match self.child {
            Child::None => false,
            Child::Catalog => !self.catalog.as_ref().is_some_and(|pane| {
                pane.read(cx).independent_catalog(self.host.window_id())
            }),
            Child::Editor { .. } => true,
        }
    }

    fn open_catalog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.child != Child::None || !self.authoring_unblocked(cx) || self.preserves_numeric_text(cx) {
            return;
        }
        let Some(macro_id) = self.selected else {
            return;
        };
        let owner = cx.weak_entity();
        let root = self.root.clone();
        let receipt = children::Receipt::Manager {
            macro_id,
            origin: Child::Catalog,
        };
        let query = self.catalog_query.clone();
        let offer = children::CatalogOffer::capture(self, macro_id);
        let pane = cx.new(|cx| children::Pane::catalog(owner, root, receipt, offer, query, window, cx));
        cx.observe(&pane, |_, _, cx| cx.notify()).detach();
        self.catalog = Some(pane);
        self.child = Child::Catalog;
        if let Some(pane) = self.catalog.as_ref().map(Entity::downgrade) {
            window.defer(cx, move |window, app| {
                let _ = pane.update(app, |pane, cx| {
                    pane.focus_trigger(window, cx);
                    pane.request_preferred_host(window, cx);
                });
            });
        }
        self.notify_child_mount(cx);
    }

    fn begin_action(
        &mut self,
        step: Option<u64>,
        action: action_draft::Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preserves_numeric_text(cx) {
            return;
        }
        let Some(item) = self.selected() else {
            return;
        };
        let block_intent = if matches!(action, action_draft::Kind::Repeat | action_draft::Kind::If | action_draft::Kind::While | action_draft::Kind::Break | action_draft::Kind::Continue) {
            match self.begin_block_intent(item, step, action) {
                Ok(intent) => Some(intent),
                Err(error) => {
                    self.status = Some(error);
                    cx.notify();
                    return;
                }
            }
        } else {
            None
        };
        let (payload, common, settings) = if let Some(id) = step {
            let Some(step) = item.steps.iter().find(|step| step.id == id) else {
                return;
            };
            (
                step.action.clone(),
                step_fields::Common::read(step),
                action_draft::StepSettings::from_step(step),
            )
        } else {
            let mut default_action = action.default_action();
            if let MkAction::FindPixel(payload) = &mut default_action {
                let Some(id) = action_draft::pixel_draft::unused_search_id(&item.steps, None) else {
                    self.status = Some("No pixel search ID is available.".into());
                    cx.notify();
                    return;
                };
                payload.search_id = id;
            }
            (
                default_action,
                step_fields::Common {
                    repeat: 1,
                    delay: 0,
                },
                action_draft::StepSettings::default(),
            )
        };
        let catalog_source = if step.is_none() {
            let Some(source) = self.catalog_source(cx) else { return; };
            Some(source)
        } else {
            None
        };
        self.begin_action_payload(
            step,
            payload,
            common,
            settings,
            block_intent,
            catalog_source,
            window,
            cx,
        );
    }

    fn begin_action_annotations(
        &mut self,
        step_id: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.preserves_numeric_text(cx) {
            return;
        }
        let Some(step) = self
            .selected()
            .and_then(|item| item.steps.iter().find(|step| step.id == step_id))
            .cloned()
        else {
            return;
        };
        let action = step.action.clone();
        let common = step_fields::Common::read(&step);
        let settings = action_draft::StepSettings::from_step(&step);
        self.begin_action_payload(
            Some(step_id),
            action,
            common,
            settings,
            None,
            None,
            window,
            cx,
        );
    }

    fn begin_action_payload(
        &mut self,
        step: Option<u64>,
        payload: MkAction,
        common: step_fields::Common,
        settings: action_draft::StepSettings,
        block_intent: Option<repeat_authoring::Intent>,
        catalog_source: Option<children::CatalogSource>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.recording_review.as_ref().is_some_and(|review| review.read(cx).editor.is_some()) {
            self.status = Some("Finish or cancel the Recording Review Action Editor first.".into());
            cx.notify();
            return;
        }
        let Some(item) = self.selected() else { return; };
        let macro_id = item.id;
        let Some(payload) = action_draft::Payload::from_action(payload) else {
            return;
        };
        let next_editor = self.next_editor.wrapping_add(1);
        let ordinary_insert = if step.is_none() && block_intent.is_none() {
            let Some(intent) = repeat_authoring::OrdinaryInsert::capture(
                next_editor, macro_id, self.draft.revision(), &self.step_selection_epoch,
                &item.steps, &self.step_selection.ids,
            ) else {
                self.status = Some("The selected insertion steps changed. Reopen Add Action.".into());
                cx.notify();
                return;
            };
            Some(intent)
        } else {
            None
        };
        self.next_editor = next_editor;
        self.ordinary_insert = ordinary_insert;
        let Some(item) = self.selected() else { return; };
        let binding_context = match &payload {
            action_draft::Payload::MouseClick { .. } | action_draft::Payload::MouseMove(_)
                | action_draft::Payload::MouseDrag(_) | action_draft::Payload::PixelCheck(_)
                | action_draft::Payload::Return(_) | action_draft::Payload::CallMacro(_)
                | action_draft::Payload::WriteClipboardText(_) =>
                Some(children::BindingContext::capture(self, item, step, &payload)),
            _ => None,
        };
        let phase = Child::Editor {
            editor: self.next_editor,
            step,
        };
        let receipt = children::Receipt::Manager {
            macro_id,
            origin: phase,
        };
        let owner = cx.weak_entity();
        let root = self.root.clone();
        self.action_editor = Some(cx.new(|cx| {
            children::Pane::editor(owner, root, receipt, payload, common, settings, block_intent, catalog_source, binding_context, window, cx)
        }));
        self.child = phase;
        if let Some(pane) = self.action_editor.as_ref().map(Entity::downgrade) {
            window.defer(cx, move |window, app| {
                let _ = pane.update(app, |pane, cx| {
                    pane.focus_trigger(window, cx);
                    pane.request_preferred_host(window, cx);
                });
            });
        }
        self.notify_child_mount(cx);
    }

    fn apply_action(
        &mut self,
        preview: children::Receipt,
        payload: MkAction,
        common: step_fields::Common,
        settings: action_draft::StepSettings,
        block_intent: Option<repeat_authoring::Intent>,
        related: children::activation::RelatedActions,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let children::Receipt::Manager { macro_id, origin: Child::Editor { editor, step }, .. } = preview else {
            return Err("This editor no longer owns the action.".into());
        };
        if !preview.matches(self.selected, self.child) {
            return Err("The selected macro or editor changed.".into());
        }
        if let MkAction::FindPixel(payload) = &payload {
            let item = self.selected().ok_or("The selected macro no longer exists.")?;
            if payload.search_id == 0 || item.steps.iter().any(|existing| {
                Some(existing.id) != step && matches!(&existing.action,
                    MkAction::FindPixel(other) if other.search_id == payload.search_id)
            }) {
                return Err("Pixel search IDs must be non-zero and unique within the macro.".into());
            }
        }
        if matches!(payload, MkAction::Return(_) | MkAction::CallMacro(_) | MkAction::WriteClipboardText(_)) {
            let context = self.action_editor.as_ref()
                .and_then(|pane| pane.read(cx).binding_context())
                .ok_or("Binding context changed. Cancel and reopen the editor.")?;
            context.check(self, step, repeat_authoring::authored_step(
                payload.clone(), common, settings.clone(),
            ))?;
        }
        if block_intent.is_some() {
            self.apply_block_intent(
                step, block_intent, repeat_authoring::authored_step(payload, common, settings), related,
            )?;
            self.step_table_epoch = Arc::new(());
            self.dismiss_child(cx);
            cx.notify();
            return Ok(());
        }

        let Some(item) = self.selected() else {
            return Err("The selected macro no longer exists.".into());
        };
        if step.is_none() && !self.ordinary_insert.as_ref().is_some_and(|intent| intent.current(
            editor, macro_id, self.draft.revision(), &self.step_selection_epoch, &item.steps, &self.step_selection.ids,
        )) {
            return Err("The macro or insertion selection changed. Reopen the action editor.".into());
        }
        let mut candidate = self.draft.clone();
        let item = candidate.macros.iter_mut().find(|item| item.id == macro_id)
            .ok_or("The selected macro no longer exists.")?;
        let applied_id = if let Some(id) = step {
            let Some(step) = item.steps.iter_mut().find(|step| {
                step.id == id && action_edit_matches(&step.action, &payload)
            }) else {
                return Err("The edited step changed. Cancel and reopen the editor.".into());
            };
            step.action = payload;
            common.apply(step);
            settings.apply(step);
            id
        } else {
            let new_step = repeat_authoring::authored_step(payload, common, settings);
            self.ordinary_insert.as_ref().ok_or("The insertion intent is unavailable.")?
                .insert(&mut candidate, new_step)?
        };
        related.insert(&mut candidate, macro_id, applied_id)?;
        self.draft.replace_preserving_step_instances(candidate);
        if step.is_none() {
            self.step_selection.replace([applied_id]);
            self.step_selection_epoch = Arc::new(());
        }
        self.step_table_epoch = Arc::new(());
        self.dismiss_child(cx);
        cx.notify();
        Ok(())
    }

    pub(super) fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.signature_editor.invalid(cx) {
            self.status = Some("Correct the signature default before moving the editor.".into());
            cx.notify();
            return;
        }
        if self.package_panel.is_some() || self.playback_hotkey.is_some() || self.busy()
            || self.authoring_confirmation.is_some()
            || self.folder_delete_pending()
            || self.close_prompt
            || self.child_blocks_manager(cx)
            || self.recording_review_depends_on_manager_host(cx)
            || !self.live(&self.mount, window)
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let visibility_revision = root
            .read(cx)
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let gesture = self
            .native
            .filter(|source| native_window_is_valid(*source))
            .map(|source| hash_dock::Gesture {
                source,
                foreground_authorized: current_foreground_identity() == Some(source.identity),
                visibility_revision,
            });
        if cfg!(windows) && gesture.is_none() {
            self.presentation_error =
                Some("The current macro editor window is unavailable.".into());
            cx.notify();
            return;
        }
        self.prior_focus = if self.step_table_focus.is_focused(window) {
            Some(ManagerFocus::StepTable)
        } else if self.description.focus_handle(cx).is_focused(window) {
            Some(ManagerFocus::Description)
        } else if self.playback_properties.slider_focus.as_ref().is_some_and(|focus| focus.is_focused(window)) {
            Some(ManagerFocus::PlaybackSlider)
        } else {
            self.manager_inputs()
                .iter()
                .position(|field| field.focus_handle(cx).is_focused(window))
                .map(ManagerFocus::Input)
                .or(self.prior_focus)
        };
        let target = !self.popout;
        let source = self.mount.clone();
        self.rehosting = true;
        self.child_dispatch_epoch = Arc::new(());
        self.presentation_error = None;
        let root = root.downgrade();
        window.defer(cx, move |_, app| {
            let _ = root.update(app, |root, cx| {
                root.start_mkmacro_rehost(target, gesture, source, cx)
            });
        });
        cx.notify();
    }

    pub(super) fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.cancel_step_drag(window, cx) { return true; }
        if self.cancel_recorder_shortcut(window, cx) {
            return true;
        }
        if self.record_options_owns_focus(window, cx) {
            return false;
        }
        if !self.live(&self.mount, window) || !self.focus_is_exact(window, cx) {
            return false;
        }
        if self.package_panel.is_some() {
            if self.busy() || self.package_panel.as_ref().is_some_and(packages::Panel::is_picking) {
                return true;
            }
            self.package_panel = None;
            cx.notify();
            return true;
        }
        if self.busy() {
            return true;
        }
        if self.folder_operation.is_some() {
            self.cancel_folder_operation(window, cx);
        } else if self.authoring_confirmation.is_some() {
            self.cancel_authoring_confirmation(window, cx);
        } else if self.close_prompt {
            self.cancel_close_prompt(window, cx);
        } else if self.child_blocks_manager(cx) {
            return false;
        } else {
            self.close(window, cx);
        }
        cx.notify();
        true
    }

    fn notify_child_mount(&self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        cx.defer(move |app| {
            let _ = root.update(app, |_, cx| cx.notify());
        });
        cx.notify();
    }

    fn dismiss_child(&mut self, cx: &mut Context<Self>) {
        self.ordinary_insert = None;
        let pane = if matches!(self.child, Child::Editor { .. }) {
            self.action_editor.take()
        } else {
            let catalog = self.catalog.take();
            if let Some(catalog) = catalog.as_ref() {
                self.catalog_query = catalog.read(cx).catalog_query(cx);
            }
            catalog
        };
        if let Some(pane) = pane {
            pane.update(cx, |pane, cx| pane.retire(cx));
        }
        self.child = self.child.after_dismissal(self.catalog.is_some());
        self.status = None;
        self.notify_child_mount(cx);
    }

    pub(super) fn children_moving(&self, cx: &App) -> bool {
        [self.catalog.as_ref(), self.action_editor.as_ref()]
            .into_iter()
            .flatten()
            .any(|pane| pane.read(cx).rehosting())
    }

    pub(super) fn close_children(&mut self, cx: &mut Context<Self>) {
        self.ordinary_insert = None;
        self.retire_find(cx);
        for pane in [self.catalog.take(), self.action_editor.take()]
            .into_iter()
            .flatten()
        {
            pane.update(cx, |pane, cx| pane.retire(cx));
        }
        self.child = Child::None;
        self.notify_child_mount(cx);
    }

    pub(super) fn begin_transfer(
        &mut self,
        source: &utility_mount::MountReceipt,
        cx: &App,
    ) -> Result<Option<u64>, String> {
        if self.playback_hotkey.is_some() || self.child_blocks_manager(cx) || self.signature_editor.invalid(cx)
            || self.recording_review_depends_on_manager_host(cx)
            || !source.matches(&self.mount)
            || !source.is_current()
            || self.pending.is_some()
            || self.recording_controls.busy()
            || self.transfer.is_some()
            || self.close_prompt
            || self.authoring_confirmation.is_some()
            || self.folder_delete_pending()
        {
            return Err("The macro editor changed before it could move.".into());
        }
        self.transfer = Some(Transfer {
            source: source.clone(),
            prepared: None,
        });
        Ok(Some(source.generation()))
    }

    pub(super) fn prepare_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.transfer_current(ticket, source, destination, window) {
            return Err("The macro editor destination changed.".into());
        }
        let mut prepared = Vec::new();
        for (index, source) in self.manager_inputs().into_iter().enumerate() {
            let value = source.read(cx).value();
            let target = cx.new(|cx| {
                let state = InputState::new(window, cx).default_value(value);
                if index == OUTLINE_FILTER { state.placeholder("Filter outline") } else { state }
            });
            let receipt = source
                .read(cx)
                .preflight_transfer_to(target.read(cx))
                .map_err(|_| "Could not prepare the macro editor inputs.".to_owned())?;
            prepared.push((target, receipt));
        }
        let description = self.description.read(cx).value().to_string();
        let description_target = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 10)
                .default_value(description)
        });
        let description_receipt = self
            .description
            .read(cx)
            .preflight_transfer_to(description_target.read(cx))
            .map_err(|_| "Could not prepare the macro description for transfer.".to_owned())?;
        if let Some(transfer) = self.transfer.as_mut() {
            transfer.prepared = Some((
                destination.clone(),
                prepared,
                description_target,
                description_receipt,
            ));
        }
        Ok(())
    }

    fn transfer_current(
        &self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        target: &utility_mount::MountReceipt,
        window: &Window,
    ) -> bool {
        self.transfer.as_ref().is_some_and(|transfer| {
            transfer.source.matches(source) && ticket == Some(source.generation())
        }) && self.mount.matches(target)
            && target.is_current()
            && self.host.window_id() == window.window_handle().window_id()
    }

    pub(super) fn commit_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
        destination: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.transfer_current(ticket, source, destination, window) {
            return Err("The macro editor destination changed.".into());
        }
        let (prepared_for, prepared, description_target, description_receipt) = self
            .transfer
            .as_mut()
            .and_then(|transfer| transfer.prepared.take())
            .ok_or_else(|| "The macro editor move was not prepared.".to_owned())?;
        if !prepared_for.matches(destination) {
            return Err("The macro editor destination changed.".into());
        }
        let mut checked = Vec::new();
        let sources = self.manager_inputs();
        if sources.len() != prepared.len() {
            return Err("The macro editor fields changed before the move.".into());
        }
        for (source, (target, receipt)) in sources.into_iter().zip(prepared) {
            let receipt = source
                .read(cx)
                .validate_transfer_to(target.read(cx), receipt)
                .map_err(|_| "The macro editor inputs changed before the move.".to_owned())?;
            checked.push((source, target, receipt));
        }
        let description_receipt = self
            .description
            .read(cx)
            .validate_transfer_to(description_target.read(cx), description_receipt)
            .map_err(|_| "The macro description changed before the move.".to_owned())?;
        let mut adopted = Vec::new();
        for (source, target, receipt) in checked {
            source
                .update(cx, |source, cx| {
                    target.update(cx, |target, cx| {
                        target.apply_prevalidated_transfer_from(source, receipt, cx)
                    })
                })
                .map_err(|_| "Could not transfer the macro editor inputs.".to_owned())?;
            adopted.push(target);
        }
        self.description
            .update(cx, |source, cx| {
                description_target.update(cx, |target, cx| {
                    target.apply_prevalidated_transfer_from(source, description_receipt, cx)
                })
            })
            .map_err(|_| "Could not transfer the macro description.".to_owned())?;
        self.description = description_target;
        self.adopt_row_inputs(adopted.into_iter(), cx);
        self.transfer = None;
        self.field_host = window.window_handle().window_id();
        self.watch(cx);
        self.install_playback_properties(false, window, cx);
        self.install_signature_editor(window, cx);
        Ok(())
    }

    pub(super) fn cancel_transfer(
        &mut self,
        ticket: Option<u64>,
        source: &utility_mount::MountReceipt,
    ) {
        if self.transfer.as_ref().is_some_and(|transfer| {
            transfer.source.matches(source) && ticket == Some(source.generation())
        }) {
            self.transfer = None;
        }
    }

    fn button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        disabled: bool,
        cx: &mut Context<Self>,
        run: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        let mount = self.mount.clone();
        let selected = self.selected;
        let child = self.child;
        let child_blocked = self.child_blocks_manager(cx);
        let prompt = self.close_prompt;
        let prompt_epoch = prompt.then(|| self.close_prompt_epoch.clone());
        Button::new(id)
            .label(label)
            .tab_stop(true)
            .disabled(
                disabled
                    || self.busy()
                    || self.fenced()
                    || self.authoring_confirmation.is_some()
                    || self.folder_operation.is_some(),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.live(&mount, window)
                    && !view.busy()
                    && view.selected == selected
                    && view.child == child
                    && view.child_blocks_manager(cx) == child_blocked
                    && view.close_prompt == prompt
                    && prompt_epoch.as_ref().is_none_or(|epoch| {
                        close_prompt_current(view.close_prompt, epoch, &view.close_prompt_epoch)
                    })
                    && view.authoring_confirmation.is_none()
                    && view.folder_operation.is_none()
                {
                    run(view, window, cx);
                }
            }))
    }

    fn filter_field(&self) -> Input {
        Input::new(&self.fields[FILTER]).aria_label("Names and descriptions")
    }

    #[inline(never)]
    fn macro_list_actions(&self, cx: &mut Context<Self>) -> AnyElement {
        let blocked = !self.authoring_unblocked(cx)
            || self.selected.is_none()
            || self.preserves_numeric_text(cx);
        div()
            .id("mkmacro-list-actions")
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(
                self.jump.button(self.button(
                    "mkmacro-duplicate",
                    "Duplicate",
                    blocked,
                    cx,
                    |view, window, cx| view.duplicate_draft(window, cx),
                )
                .small(), "duplicate", "Duplicate", !blocked, cx),
            )
            .child(
                self.jump.target(self.button(
                    "mkmacro-delete",
                    "Delete",
                    blocked,
                    cx,
                    |view, window, cx| view.request_delete(window, cx),
                )
                .small()
                .track_focus(&self.delete_trigger_focus), "delete", "Delete", TargetKind::Button,
                    (!blocked).then(|| self.delete_trigger_focus.clone()), cx),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn macro_list(&self, cx: &mut Context<Self>) -> AnyElement {
        let pending_number = self.preserves_numeric_text(cx);
        let query = self.fields[FILTER].read(cx).value().trim().to_lowercase();
        let mut list = div()
            .id("mkmacro-macro-list")
            .flex()
            .flex_col()
            .gap_1()
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.list_scroll);
        let destinations = Rc::new(folder_groups(&self.draft));
        for (folder, title) in destinations.iter().cloned() {
            let rows = self
                .draft
                .macros
                .iter()
                .filter(|item| {
                    macro_belongs_to_folder(&self.draft, item, folder)
                        && macro_matches_query(item, &query)
                })
                .collect::<Vec<_>>();
            if !query.is_empty() && rows.is_empty() {
                continue;
            }
            let mut group = div()
                .id(match folder {
                    Some(id) => ElementId::from(("mkmacro-folder", id)),
                    None => ElementId::from("mkmacro-unfiled"),
                })
                .flex()
                .flex_col()
                .items_start()
                .gap_1();
            if let Some(folder_id) = folder {
                group = group.child(self.folder_header(folder_id, &title, !query.is_empty(), cx));
                if folders::is_collapsed(&self.collapsed_folders, folder_id, !query.is_empty()) {
                    list = list.child(group);
                    continue;
                }
            } else {
                group = group.child(Label::new(title).id("mkmacro-folder-title"));
            }
            for item in rows {
                let id = item.id;
                let row = self.jump.button(
                    self.button(
                        ("mkmacro-row", id),
                        item.name.clone(),
                        self.child_blocks_manager(cx) || self.close_prompt || pending_number,
                        cx,
                        move |view, window, cx| {
                            if !view.preserves_numeric_text(cx)
                                && view.draft.macros.iter().any(|item| item.id == id)
                                && view.settle_playback_values(window, cx)
                            {
                                view.sync_description_draft(cx);
                                view.select(Some(id), window, cx);
                            }
                        },
                    )
                    .selected(self.selected == Some(id)),
                    format!("macro/{id}"), &item.name, !pending_number, cx,
                );
                group = group.child(if pending_number || !self.authoring_unblocked(cx) || self.baseline.is_none() {
                    row
                } else {
                    self.macro_row_menu(row, item, destinations.clone(), cx)
                });
            }
            list = list.child(group);
        }
        div()
            .w(px(220.))
            .max_w(gpui::relative(step_fields::MACRO_LIST_SHARE))
            .min_w(px(if self.outline.open { 104. } else { 178. }))
            .flex_shrink(2.)
            .flex()
            .flex_col()
            .gap_2()
            .child(Label::new("Macros").id("mkmacro-list-title"))
            .child(self.macro_creation_buttons(pending_number, cx))
            .child(self.macro_list_actions(cx))
            .child(Label::new("Search").id("mkmacro-filter-label"))
            .child(
                div()
                    .id("mkmacro-filter-field")
                    .child(self.jump.target(
                        self.filter_field().disabled(!self.authoring_unblocked(cx)),
                        "input/filter", "Search", TargetKind::TextEntry,
                        self.authoring_unblocked(cx).then(|| self.fields[FILTER].focus_handle(cx)), cx,
                    )),
            )
            .child(list)
            .into_any_element()
    }

    #[inline(never)]
    fn properties(&self, cx: &mut Context<Self>) -> AnyElement {
        let area = div()
            .id("mkmacro-properties")
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .gap_2();
        let properties = div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w_full()
            .gap_2()
            .child(self.properties_heading(cx));
        let Some(item) = self.selected() else {
            return area
                .child(div().id("mkmacro-property-scroll").min_h(px(0.)).overflow_y_scroll()
                    .track_scroll(&self.property_scroll)
                    .child(properties
                        .child(Label::new(if self.property_presentation.show_sections() {
                            "Select a macro to edit its properties."
                        } else { "No macro selected." }).id("mkmacro-properties-empty"))
                        .when(self.property_presentation.show_sections(), |area| {
                            area.child(self.recording_properties(cx))
                        }))
                    .vertical_scrollbar(&self.property_scroll))
                .child(self.runtime_inspector(cx))
                .children(self.diagnostics_panel(cx))
                .into_any_element();
        };
        let breakpoint_header_color =
            appearance::to_hsla(appearance::current(cx).palette.primary_text);
        let cells = |id: ElementId, values: [String; 8]| {
            let mut row = div().id(id).flex().items_center().gap(px(step_fields::StepColumn::GAP));
            for (column, value) in step_fields::StepColumn::ALL.into_iter().zip(values) {
                let heading = SharedString::from(value);
                let tooltip = heading.clone();
                let heading_id = ("mkmacro-step-cell", column as u64);
                let content = if cfg!(windows) && matches!(column, step_fields::StepColumn::Breakpoint) {
                    div()
                        .id(heading_id)
                        .role(Role::Group)
                        .aria_label(heading)
                        .w_full()
                        .flex()
                        .justify_center()
                        .items_center()
                        .child(step_fields::breakpoint_outline(breakpoint_header_color))
                        .into_any_element()
                } else {
                    Label::new(heading)
                        .id(heading_id)
                        .text_size(px(13.))
                        .w_full()
                        .min_w(px(0.))
                        .truncate()
                        .into_any_element()
                };
                row = row.child(
                    column
                        .size_cell(div().id(("mkmacro-step-heading", column as u64)))
                        .overflow_hidden()
                        .tooltip(move |_, cx| {
                            cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(tooltip.clone()))
                                .into()
                        })
                        .child(content),
                );
            }
            row.w_full().pr(px(step_fields::STEP_EDIT_WIDTH + step_fields::STEP_EDIT_GAP))
        };
        let locked = !self.authoring_unblocked(cx);
        let snapshot = self
            .root
            .upgrade()
            .and_then(|root| root.read(cx).mkmacro_playback.snapshot());
        let breakpoints_locked = step_fields::breakpoint_edit_locked(snapshot.as_ref().map(|snapshot| snapshot.state));
        let properties = properties
            .child(self.identity_properties(item, locked, cx))
            .when(self.property_presentation.show_sections(), |area| {
                area.child(self.activation_properties(item, cx))
                    .child(self.playback_properties_view(item, locked, cx))
                    .child(self.signature_properties(item, locked, cx))
                    .child(self.recording_properties(cx))
            });
        let inline_diagnostics = self.inline_diagnostics(item.id);
        let flat = step_fields::flat_step_rows(&item.steps);
        let empty_table = item.steps.is_empty() && !locked;
        let empty_mount = self.mount.clone();
        let empty_macro = item.id;
        let table = div()
            .id("mkmacro-steps-table")
            .role(Role::Group)
            .aria_label("Macro steps")
            .track_focus(&self.step_table_focus)
            .when(empty_table, |table| {
                table.tab_index(0).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _, window, cx| {
                        if view.live(&empty_mount, window)
                            && view.authoring_unblocked(cx)
                            && view.selected().is_some_and(|item| item.id == empty_macro && item.steps.is_empty())
                            && !window.has_active_dialog(cx)
                            && !window.has_active_prompt()
                        {
                            view.step_table_focus.focus(window, cx);
                        }
                    }),
                )
            })
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(53.))
            .min_w(px(0.))
            .gap(px(1.))
            .child(
                cells(
                    "mkmacro-step-columns".into(),
                    [
                        "●", "#", "Enabled", "Action", "Details", "Repeat", "Delay", "Status",
                    ]
                    .map(str::to_owned),
                )
                .flex_shrink_0(),
            );
        let mut rows = div().flex().flex_col().flex_shrink_0().w_full().gap(px(1.));
        let mut boundaries = Vec::new();
        for projection in self.step_folds.project(item.id, &item.steps, flat) {
            let step = &item.steps[projection.source_index];
            let (kind, mut text) = match &step.action {
                MkAction::Delay(delay) => (
                    "Delay",
                    match delay.mode {
                        MkDelayMode::Fixed => format!("Fixed {} ms", delay.fixed_ms),
                        MkDelayMode::RandomRange => {
                            format!("{}–{} ms", delay.minimum_ms, delay.maximum_ms)
                        }
                    },
                ),
                MkAction::KeyPress(key) => (
                    "Key Press",
                    multi_launcher::mkmacro::keyboard::display_name(key),
                ),
                MkAction::KeyDown(key) => (
                    "Key Down",
                    multi_launcher::mkmacro::keyboard::display_name(key),
                ),
                MkAction::KeyUp(key) => (
                    "Key Up",
                    multi_launcher::mkmacro::keyboard::display_name(key),
                ),
                MkAction::Hotkey(keys) => (
                    "Hotkey",
                    keys.iter()
                        .map(multi_launcher::mkmacro::keyboard::display_name)
                        .collect::<Vec<_>>()
                        .join(" + "),
                ),
                MkAction::MouseClick(payload) => (
                    "Mouse Click",
                    format!("{:?} × {}", payload.button, payload.clicks),
                ),
                action @ (MkAction::MouseMove(_) | MkAction::MouseDrag(_) | MkAction::MouseDown(_) | MkAction::MouseUp(_) | MkAction::ClickWithinRegion(_)) => (
                    multi_launcher::gui::mkmacro_dialog::action_catalog::action_name(action),
                    multi_launcher::gui::mkmacro_dialog::action_catalog::action_details(action),
                ),
                MkAction::MouseScroll { axis, i32_delta } => {
                    use multi_launcher::mkmacro::editor_mutation::{
                        MouseScrollDirection, mouse_scroll_direction, mouse_scroll_notches,
                    };
                    let direction = match mouse_scroll_direction(*axis, *i32_delta) {
                        MouseScrollDirection::VerticalUp => "Vertical Up",
                        MouseScrollDirection::VerticalDown => "Vertical Down",
                        MouseScrollDirection::HorizontalLeft => "Horizontal Left",
                        MouseScrollDirection::HorizontalRight => "Horizontal Right",
                    };
                    (
                        "Mouse Scroll",
                        mouse_scroll_notches(*i32_delta).map_or_else(
                            || format!("{direction} · raw {i32_delta}"),
                            |notches| format!("{direction} × {notches}"),
                        ),
                    )
                }
                MkAction::Text(payload) => {
                    use multi_launcher::mkmacro::MkTextMode;
                    let mode = match payload.mode {
                        MkTextMode::Type => "Type",
                        MkTextMode::Paste => "Paste",
                    };
                    (
                        "Text",
                        format!("{mode} {}", payload.text.lines().next().unwrap_or_default()),
                    )
                }
                action => (
                    multi_launcher::gui::mkmacro_dialog::action_catalog::action_name(action),
                    multi_launcher::gui::mkmacro_dialog::action_catalog::action_details(action),
                ),
            };
            if let Some(disclosure) = &projection.block
                && disclosure.collapsed
            {
                use std::fmt::Write as _;
                let hidden = disclosure.block.closer_index - disclosure.block.opener_index;
                let _ = write!(text, " — {hidden} hidden steps");
            }
            let status = snapshot.as_ref().and_then(|snapshot| {
                playback::step_status_presentation(snapshot, item.id, step.id)
            });
            let mut indicators = Vec::with_capacity(3);
            if step.metadata.accent != multi_launcher::mkmacro::MkStepAccent::Default {
                indicators.push(format!("● {:?}", step.metadata.accent));
            }
            if step.metadata.bookmarked {
                indicators.push("★".to_owned());
            }
            if !step.metadata.comment.is_empty() {
                indicators.push("≡".to_owned());
            }
            let annotations = if indicators.is_empty() {
                String::new()
            } else {
                format!("{} · ", indicators.join(" "))
            };
            let label = if step.metadata.label.is_empty() {
                String::new()
            } else {
                format!("{} — ", step.metadata.label)
            };
            let text = format!("{annotations}{label}{text}");
            let after = projection.block.as_ref().filter(|block| block.collapsed)
                .map_or(step.id, |block| block.block.closer_id);
            boundaries.push((step.id, after));
            let row = self.step_row(
                item.id,
                step,
                projection,
                kind,
                text,
                status,
                inline_diagnostics.step_badge(self, step.id, cx),
                locked,
                flat,
                breakpoints_locked,
                cx,
            );
            let id = step.id;
            rows = rows.child(
                div()
                    .flex()
                    .w_full()
                    .items_center()
                    .gap(px(step_fields::STEP_EDIT_GAP))
                    .child(row)
                    .child(
                        div()
                            .w(px(step_fields::STEP_EDIT_WIDTH))
                            .flex_shrink_0()
                            .children(action_draft::Kind::of(&step.action).map(|kind| {
                                self.button(
                                    ("mkmacro-edit-delay", id),
                                    "Edit",
                                    locked || self.preserves_numeric_text(cx),
                                    cx,
                                    move |view, window, cx| {
                                        view.begin_action(Some(id), kind, window, cx)
                                    },
                                )
                                .w_full()
                            })),
                    ),
            );
        }
        let body = div()
            .id("mkmacro-step-body")
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(33.))
            .min_w(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.step_body_scroll);
        let body = self.step_drop_body(body, rows, boundaries, cx);
        area
            .child(
                div()
                    .id("mkmacro-property-scroll")
                    .min_h(px(0.))
                    .overflow_y_scroll()
                    .track_scroll(&self.property_scroll)
                    .child(properties)
                    .vertical_scrollbar(&self.property_scroll),
            )
            .child(self.runtime_inspector(cx))
            .children(self.diagnostics_panel(cx))
            .children(inline_diagnostics.macro_notices(cx))
            .child(
                table.child(
                    body.vertical_scrollbar(&self.step_body_scroll),
                ),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn identity_properties(
        &self,
        item: &MkMacro,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.property_presentation.show_sections() {
            div()
                .id("mkmacro-identity")
                .flex()
                .flex_col()
                .gap_2()
                .child(self.property_disclosure(properties_presentation::Disclosure::Identity, "mkmacro-identity-disclosure", "Identity", cx))
                .when(self.property_presentation.identity_open(), |identity| identity
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(Label::new("Name").id("mkmacro-name-label"))
                        .child(
                            div().id("mkmacro-name-field").w(px(280.)).child(
                                self.jump.target(Input::new(&self.fields[NAME])
                                    .aria_label("Name")
                                    .disabled(locked), "input/name", "Name", TargetKind::TextEntry,
                                    (!locked).then(|| self.fields[NAME].focus_handle(cx)), cx),
                            ),
                        ),
                )
                .child(Label::new("Description").id("mkmacro-description-label"))
                .child(
                    div()
                        .id("mkmacro-description-field")
                        .w_full()
                        .min_h(px(54.))
                        .child(
                            self.jump.target(Textarea::new(&self.description)
                                .aria_label("Description")
                                .disabled(locked), "input/description", "Description", TargetKind::TextEntry,
                                (!locked).then(|| self.description.focus_handle(cx)), cx),
                        ),
                )
                .child(self.enabled_control(item.id, item.enabled, locked, cx))
                .child(self.folder_assignment(item.id, item.folder_id, locked, cx)))
                .into_any_element()
        } else {
            div()
                .id("mkmacro-compact-identity")
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(Label::new(item.name.clone()).id("mkmacro-summary-name"))
                .child(
                    Label::new(if item.enabled { "Enabled" } else { "Disabled" })
                        .id("mkmacro-summary-enabled"),
                )
                .children(displayed_folder_id(&self.draft, item).map(|_| {
                    Label::new(format!(
                        "Folder: {}",
                        displayed_folder_name(&self.draft, item)
                    ))
                    .id("mkmacro-summary-folder")
                }))
                .children(item.hotkey.as_ref().map(|hotkey| {
                    let chord = hotkey.modifiers.iter().chain(std::iter::once(&hotkey.key))
                        .map(multi_launcher::mkmacro::display_name).collect::<Vec<_>>().join(" + ");
                    Label::new(format!("Hotkey: {chord}")).id("mkmacro-summary-hotkey")
                }))
                .into_any_element()
        }
    }

    #[inline(never)]
    fn folder_assignment(
        &self,
        macro_id: u64,
        current_folder: Option<u64>,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let effective_current = self
            .selected()
            .filter(|item| item.id == macro_id)
            .map(|item| displayed_folder_id(&self.draft, item))
            .unwrap_or(
                current_folder
                    .filter(|id| self.draft.folders.iter().any(|folder| folder.id == *id)),
            );
        let mount = self.mount.clone();
        let owner = cx.weak_entity();
        let choices = folder_choices(&self.draft);
        let caption = choices
            .iter()
            .find_map(|(folder, name)| (*folder == effective_current).then(|| name.clone()))
            .unwrap_or_else(|| "Unfiled".into());
        let focus = self.jump.handle("folder", cx).filter(|_| !locked);
        div()
            .id("mkmacro-folder-assignment")
            .flex()
            .items_center()
            .gap_2()
            .child(Label::new("Folder").id("mkmacro-folder-assignment-label"))
            .child(
                self.jump.target(Button::new("mkmacro-folder-selector")
                    .when_some(focus.as_ref(), |button, focus| button.track_focus(focus))
                    .label(caption)
                    .small()
                    .disabled(locked)
                    .tab_stop(!locked)
                    .dropdown_menu(move |mut menu, _, _| {
                        for (folder_id, name) in &choices {
                            let folder_id = *folder_id;
                            let owner = owner.clone();
                            let mount = mount.clone();
                            let name = name.clone();
                            menu = menu.item(
                                PopupMenuItem::new(name)
                                    .checked(effective_current == folder_id)
                                    .on_click(move |_, window, app| {
                                        let _ = owner.update(app, |view, cx| {
                                            if view.live(&mount, window)
                                                && view.authoring_unblocked(cx)
                                                && view.selected == Some(macro_id)
                                                && assign_macro_folder(
                                                    &mut view.draft,
                                                    macro_id,
                                                    folder_id,
                                                )
                                            {
                                                view.status = None;
                                                cx.notify();
                                            }
                                        });
                                    }),
                            );
                        }
                        menu
                    }), "folder", "Folder", TargetKind::ComboBox, focus, cx),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn enabled_control(
        &self,
        macro_id: u64,
        enabled: bool,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let owner = cx.weak_entity();
        let mount = self.mount.clone();
        let theme = cx.theme();
        let indicator = CheckboxIndicator::new()
            .checked(enabled)
            .size(px(16.))
            .rounded(px(3.))
            .border_1()
            .border_color(theme.border)
            .when(enabled, |indicator| {
                indicator
                    .bg(theme.accent)
                    .text_color(theme.accent_foreground)
            })
            .flex()
            .text_size(px(12.))
            .line_height(px(14.))
            .items_center()
            .justify_center()
            .child(if enabled { "✓" } else { "" });
        let focus = self.jump.handle("enabled", cx).filter(|_| !locked);
        self.jump.target(Checkbox::new("mkmacro-macro-enabled")
            .when_some(focus.as_ref(), |control, focus| control.track_focus(focus).tab_stop(true))
            .checked(enabled)
            .disabled(locked)
            .accessibility_label("Enabled")
            .rounded(px(3.))
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible({
                let ring = theme.ring;
                move |style| style.border_color(ring)
            })
            .on_change(move |state, _, window, app| {
                let _ = owner.update(app, |view, cx| {
                    if view.live(&mount, window)
                        && view.authoring_unblocked(cx)
                        && view.selected == Some(macro_id)
                        && let Some(item) = view.selected_mut()
                    {
                        item.enabled = state == CheckboxState::Checked;
                        view.status = None;
                        cx.notify();
                    }
                });
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(indicator)
                    .child(Label::new("Enabled").id("mkmacro-macro-enabled-label")),
            ), "enabled", "Enabled", TargetKind::Checkbox, focus, cx)
    }

    #[inline(never)]
    fn native_manager_children(&self, window: &Window, cx: &App) -> Vec<AnyElement> {
        if !self.popout || self.close_prompt {
            return Vec::new();
        }
        let mut children: Vec<AnyElement> = [self.catalog.as_ref(), self.action_editor.as_ref()]
            .into_iter()
            .enumerate()
            .filter_map(|(index, pane)| Some((index, pane?)))
            .filter(|(_, pane)| pane.read(cx).in_host(window))
            .map(|(index, pane)| {
                let panel = div()
                    .id(("mkmacro-native-child", index as u64))
                    .absolute()
                    .top(px(46.))
                    .w(px(330.))
                    .h(px(250.))
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .child(pane.clone());
                if index == 0 {
                    panel.right_2().into_any_element()
                } else {
                    panel.left_2().into_any_element()
                }
            })
            .collect();
        if let Some(pane) = self.recording_review.as_ref()
            .filter(|pane| pane.read(cx).in_host(window) && !pane.read(cx).popout)
        {
            children.push(
                div()
                    .id("mkmacro-native-recording-review")
                    .absolute()
                    .top(px(46.))
                    .left_2()
                    .right_2()
                    .bottom_2()
                    .border_1()
                    .border_color(cx.theme().border)
                    .bg(cx.theme().background)
                    .child(pane.clone())
                    .into_any_element(),
            );
        }
        children
    }
    #[inline(never)]
    fn child_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let panel = div()
            .id("mkmacro-child-panel")
            .absolute()
            .top(px(46.))
            .right_2()
            .w(px(330.))
            .p_3()
            .rounded_md()
            .border_1()
            .border_color(cx.theme().border)
            .bg(cx.theme().background)
            .flex()
            .flex_col()
            .gap_2();
        if self.close_prompt {
            return Some(
                panel
                    .occlude()
                    .child(Label::new("Unsaved MkMacro changes").id("mkmacro-unsaved-title"))
                    .child(
                        Label::new(if matches!(self.child, Child::Editor { .. }) {
                            "Cancel to return to the action editor and apply changes. Discard closes both and drops all unsaved edits."
                        } else if self.authoring_rows_valid(cx) {
                            "Save changes to this macro document before closing?"
                        } else {
                            "Discard changes, or cancel and correct the invalid step settings."
                        })
                        .id("mkmacro-unsaved-instructions")
                        .whitespace_normal(),
                    )
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .child(self.button(
                                "mkmacro-close-save",
                                "Save",
                                !close_prompt_can_save(self.child, self.authoring_rows_valid(cx)),
                                cx,
                                |view, window, cx| {
                                    if view.close_prompt_interaction_current(window, cx) {
                                        view.save(true, None, window, cx);
                                    }
                                },
                            ))
                            .child(self.button(
                                "mkmacro-close-discard",
                                "Discard",
                                false,
                                cx,
                                |view, window, cx| {
                                    if view.close_prompt_interaction_current(window, cx) {
                                        view.finish_close(window, cx);
                                    }
                                },
                            ))
                            .child(self.button(
                                "mkmacro-close-cancel",
                                "Cancel",
                                false,
                                cx,
                                |view, window, cx| view.cancel_close_prompt(window, cx),
                            )),
                    )
                    .into_any_element(),
            );
        }
        None
    }
}

impl Manager {
    #[inline(never)]
    fn rehost_button(&self, cx: &mut Context<Self>) -> AnyElement {
        let mount = self.mount.clone();
        Button::new("mkmacro-rehost")
            .label(if self.popout { "Dock" } else { "Pop Out" })
            .tab_stop(true)
            .disabled(
                self.child_blocks_manager(cx)
                    || self.recording_review_depends_on_manager_host(cx)
                    || self.close_prompt
                    || self.busy()
                    || self.fenced()
                    || self.authoring_confirmation.is_some()
                    || self.folder_delete_pending(),
            )
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.live(&mount, window) {
                    view.request_rehost(window, cx);
                }
            }))
            .into_any_element()
    }

    fn save_enabled(&self, cx: &App) -> bool {
        self.authoring_unblocked(cx) && self.baseline.is_some() && self.dirty(cx) && self.authoring_rows_valid(cx)
    }

    #[inline(never)]
    fn toolbar(&self, record: AnyElement, cx: &mut Context<Self>) -> AnyElement {
        let save_enabled = self.save_enabled(cx);
        let subsets = self.normal_subsets(cx);
        let scoped = self.child_blocks_manager(cx) || self.close_prompt;
        let recording_review_blocks_playback = self.recording_review_block_reason().is_some();
        let active = self.active_run(cx);
        let active_state = self.active_run_state(cx);
        let debug_supported = self.selected.is_some_and(|id| playback::editor_debug_supported(&self.draft, id));
        let recording_review_available = self.has_recording_review()
            || !matches!(multi_launcher::mkmacro::runtime::recording_review_pending(), Ok(false));
        div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_1()
            .child(self.rehost_button(cx))
            .child(self.jump.button(self.button(
                "mkmacro-refresh-checks",
                "Refresh checks",
                !self.can_refresh_environment(cx),
                cx,
                |view, window, cx| view.request_environment_refresh(window, cx),
            ).tooltip("Check external image files and connected monitors"),
                "refresh", "Refresh checks", self.can_refresh_environment(cx), cx))
            .child(self.jump.button(self.button(
                "mkmacro-save",
                "Save",
                !save_enabled,
                cx,
                |view, window, cx| view.save(false, None, window, cx),
            ), "save", "Save", save_enabled, cx))
            .children(recording_review_available.then(|| {
                Button::new("mkmacro-open-recording-review")
                    .label(if self.has_recording_review() { "Open Recording Review" } else { "Open queued Recording Review" })
                    .small()
                    .tab_stop(true)
                    .disabled(scoped || self.fenced())
                    .on_click(cx.listener(|view, _, window, cx| view.open_recording_review(window, cx)))
            }))
            .child(self.step_search_menu(cx))
            .child(self.package_toolbar(cx))
            .child(self.jump.button(self.button(
                "mkmacro-add-action",
                "+ Action",
                self.child != Child::None || scoped || self.selected.is_none() || self.preserves_numeric_text(cx),
                cx,
                |view, window, cx| view.open_catalog(window, cx),
            ), "add-action", "Add Action", self.selected.is_some() && !self.preserves_numeric_text(cx), cx))
            .child(
                self.button(
                    "mkmacro-run",
                    "Run",
                    scoped
                        || recording_review_blocks_playback
                        || self.selected().is_none_or(|item| !item.enabled)
                        || self.baseline.is_none()
                        || active.is_some()
                        || !self.rows_valid(cx),
                    cx,
                    |view, window, cx| view.start_run(window, cx),
                )
                .track_focus(&self.run_focus),
            )
            .child(self.debug_menu_button(scoped || recording_review_blocks_playback, debug_supported, cx))
            .child(self.pause_button(active, active_state, cx))
            .child(self.resume_button(active, active_state, cx))
            .child(self.stop_button(active, cx))
            .child(self.normal_subset_button(true, subsets.from, cx))
            .child(self.normal_subset_button(false, subsets.selected, cx))
            .child(self.button(
                "mkmacro-undo-recording-insert",
                "Undo Recording Insert",
                scoped || !self.can_undo_recording_insert(),
                cx,
                |view, window, cx| view.undo_recording_insert(window, cx),
            ))
            .child(self.button(
                "mkmacro-redo-recording-insert",
                "Redo Recording Insert",
                scoped || !self.can_redo_recording_insert(),
                cx,
                |view, window, cx| view.redo_recording_insert(window, cx),
            ))
            .child(record)
            .into_any_element()
    }

    #[inline(never)]
    fn editor_body(&self, cx: &mut Context<Self>) -> AnyElement {
        let list = self.macro_list(cx);
        let properties = self.properties(cx);
        div()
            .flex()
            .flex_1()
            .min_h(px(0.))
            .gap(px(step_fields::PANE_GAP))
            .child(list)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w(px(step_fields::StepColumn::table_minimum()))
                    .min_h(px(0.))
                    .child(properties),
            )
            .children((!self.draft.macros.is_empty()).then(|| self.outline_rail(cx)))
            .into_any_element()
    }
}

impl Render for Manager {
    #[inline(never)]
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.mounted(window.window_handle().window_id(), self.popout) {
            return Empty.into_any_element();
        }
        self.drain_pending_recordings(window, cx);
        if self.field_host != window.window_handle().window_id() || self.playback_hotkey.is_some()
            || self.invocation_parameters.is_some() || self.package_panel.is_some()
        {
            self.jump = jump::Paint::default();
        }
        if self.field_host != window.window_handle().window_id() {
            return div()
                .id("mkmacro-transfer")
                .role(Role::Group)
                .aria_label(TITLE)
                .track_focus(&self.focus)
                .size_full()
                .into_any_element();
        }
        if self.playback_hotkey.is_some() {
            return self.playback_hotkey_panel(cx).into_any_element();
        }
        if self.invocation_parameters.is_some() {
            return self.invocation_parameters_panel(window, cx).into_any_element();
        }
        if self.package_panel.is_some() {
            return self.package_panel_view(window, cx).into_any_element();
        }
        if !self.rehosting {
            self.ensure_playback_host(window, cx);
            self.ensure_record_options_host(window, cx);
            if self.step_table_focus.is_focused(window) {
                self.prior_focus = Some(ManagerFocus::StepTable);
            } else if self.description.focus_handle(cx).is_focused(window) {
                self.prior_focus = Some(ManagerFocus::Description);
            } else if self.playback_properties.slider_focus.as_ref().is_some_and(|focus| focus.is_focused(window)) {
                self.prior_focus = Some(ManagerFocus::PlaybackSlider);
            } else if let Some(index) = self
                .manager_inputs()
                .iter()
                .position(|field| field.focus_handle(cx).is_focused(window))
            {
                self.prior_focus = Some(ManagerFocus::Input(index));
            }
        }
        self.step_folds.reconcile(&self.draft, &self.step_table_epoch);
        self.sync_step_rows(window, cx);
        self.refresh_diagnostics(cx);
        self.refresh_outline(cx);
        self.collapsed_folders
            .retain(|id| self.draft.folders.iter().any(|folder| folder.id == *id));
        let notice = self
            .find_host_error()
            .or(self.status.as_deref())
            .or(self.presentation_error.as_deref())
            .or(self.geometry_error.as_deref())
            .or((self.baseline.is_none() && self.busy()).then_some("Loading macro document…"))
            .map(str::to_owned);
        let command_failed = self
            .status
            .as_deref()
            .is_some_and(|status| status.starts_with("Command failed:"));
        let unsaved = self.dirty(cx);
        self.publish_recorder_shortcuts();
        let jump = self.prepare_jump(window, cx);
        let (record, recording_strip) = self.recording_controls.toolbar(self, cx);
        let danger = cx.theme().danger;
        let warning = cx.theme().warning;
        let mount = self.mount.clone();
        let cancel_mount = mount.clone();
        let playback = self
            .root
            .upgrade()
            .and_then(|root| root.read(cx).mkmacro_playback.editor_status(notice.is_some()).map(str::to_owned));
        div()
            .id("mkmacro-manager")
            .role(Role::Group)
            .aria_label(TITLE)
            .key_context("MkMacroPane")
            .capture_action(cx.listener(|view, _: &MkMacroJump, window, cx| {
                view.open_jump_shortcut(window, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(move |view, _: &gpui_kit::base::actions::Cancel, window, cx| {
                if view.live(&cancel_mount, window) && view.cancel_recorder_shortcut(window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if view.marker_menu.owns_focus(window, cx)
                    && view.live(&cancel_mount, window)
                    && !window.has_active_dialog(cx)
                    && view.marker_menu_sources_current(window, cx)
                {
                    // Let PopupMenu's Cancel handler dismiss the menu and restore focus after
                    // the checked manager close has either completed or opened its dirty prompt.
                    view.close(window, cx);
                }
            }))
            .track_focus(&self.focus)
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.))
            .p_2()
            .gap_2()
            .capture_key_up(cx.listener(|view, event: &KeyUpEvent, _, cx| {
                view.release_recorder_shortcut(&event.keystroke.key, cx);
            }))
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                    && view.live(&mount, window)
                    && !window.has_active_dialog(cx)
                    && !window.has_active_prompt()
                    && (event.is_held || view.close_prompt)
                {
                    if !event.is_held {
                        view.cancel_close_prompt(window, cx);
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if view.find_contains_focus(window, cx)
                    && !view.child_blocks_manager(cx)
                    && !view.close_prompt
                    && view.authoring_confirmation.is_none()
                    && view.folder_operation.is_none()
                {
                    return;
                }
                if view.handle_find_key(event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "enter"
                    && view.live(&mount, window)
                    && view.unwrap_if_confirm_neutral(window)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if view.authoring_confirmation.is_some()
                    && event.keystroke.key == "tab"
                    && view.live(&mount, window)
                {
                    view.cycle_confirmation_focus(event.keystroke.modifiers.shift, window, cx);
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if view.handle_folder_key(&mount, event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if view.handle_step_table_key(&mount, event, window, cx) {
                    window.prevent_default();
                    cx.stop_propagation();
                    return;
                }
                if event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                    && view.live(&mount, window)
                    && !window.has_active_dialog(cx)
                    && view.handle_escape(window, cx)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .child(self.toolbar(record, cx))
            .children(unsaved.then(|| {
                Label::new("Unsaved changes")
                    .id("mkmacro-unsaved-status")
                    .text_color(warning)
            }))
            .children(recording_strip)
            .children(notice.map(|notice| {
                let label = Label::new(notice);
                let label = if command_failed {
                    label.text_color(danger)
                } else {
                    label
                };
                div()
                    .id("mkmacro-status")
                    .when(command_failed, |status| status.role(Role::Alert))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .children(command_failed.then(|| {
                        div().size(px(7.)).rounded_full().bg(danger)
                    }))
                    .child(label)
            }))
            .children(playback.map(|status| Label::new(status).id("mkmacro-runtime-status")))
            .child(self.editor_body(cx))
            .children(self.native_manager_children(window, cx))
            .children(self.child_panel(cx))
            .children(self.authoring_confirmation_panel(cx))
            .children(self.folder_delete_panel(cx))
            .children(self.render_marker_menu(window, cx))
            .children(jump)
            .into_any_element()
    }
}

impl RootWindow {
    fn restore_mkmacro_editor_after_close_cancel(
        &mut self,
        request: CloseEditorReturn,
        source_native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !request.current(self, cx) {
            return;
        }
        let (Some(manager), Some(pane)) = (request.manager.upgrade(), request.pane.upgrade()) else {
            return;
        };
        let source = window.window_handle();
        let manager = manager.read(cx);
        if !manager.mounted(source.window_id(), manager.popout) || manager.native != source_native {
            return;
        }
        let source_popout = manager.popout;
        let pane_mount = request.pane_mount.clone();
        if pane.read(cx).mounted(source.window_id(), false) {
            if !source_popout
                && !self.focus_mkmacro_child_dock(EDITOR_KEY, &pane_mount, window, cx)
            {
                return;
            }
            pane.update(cx, |pane, cx| pane.finish_focus(window, cx));
            return;
        }

        let Some(source_native) = source_native else { return; };
        let source_current = if source_popout {
            self.mkmacro_popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == source.window_id() && popup.native == Some(source_native)
            }) && checked_hash_popup_visible(source_native)
        } else {
            self.root_window.is_some_and(|host| host.window_id() == source.window_id())
                && self.native_window == Some(source_native)
        };
        if !source_current {
            return;
        }
        let Some(popup) = self.mkmacro_children.editor.popup.as_ref() else { return; };
        let (host, Some(native)) = (popup.window, popup.native) else { return; };
        if !pane.read(cx).mounted(host.window_id(), true) {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let live_mount = request.manager_mount.clone();
        let live_pane = request.pane_mount.clone();
        let checked = request.clone();
        let target = request.pane.clone();
        let finish_mount = request.pane_mount.clone();
        let delivery = utility_host::ForegroundDelivery::start_unbound(
            cx,
            permit,
            (source, source_native),
            (host, native),
            move |root, _, cx| {
                checked.current(root, cx)
                    && root.mkmacro_children.editor.popup.as_ref().is_some_and(|popup| {
                        popup.window.window_id() == host.window_id() && popup.native == Some(native)
                    })
                    && checked.pane.upgrade().is_some_and(|pane| pane.read(cx).mounted(host.window_id(), true))
                    && if source_popout {
                        root.mkmacro_popup.as_ref().is_some_and(|popup| {
                            popup.window.window_id() == source.window_id() && popup.native == Some(source_native)
                        })
                    } else {
                        root.native_window == Some(source_native)
                            && root.root_window.is_some_and(|host| host.window_id() == source.window_id())
                    }
            },
            move || {
                live_mount.is_current()
                    && live_pane.is_current()
                    && if source_popout {
                        checked_hash_popup_visible(source_native)
                    } else {
                        json_utility::native_host_current(&visibility, revision, Some(source_native), false)
                    }
            },
            || true,
            move |window, app| {
                let Some(pane) = target.upgrade() else { return false; };
                pane.update(app, |pane, cx| {
                    if !request.pane_mount.matches(&pane.receipt())
                        || !pane.mounted(window.window_handle().window_id(), true)
                        || !pane.scope_current(cx)
                    {
                        return false;
                    }
                    pane.finish_focus(window, cx);
                    true
                })
            },
            move |root, _, _| {
                if let Some(popup) = root.mkmacro_children.editor.popup.as_mut()
                    && popup.window.window_id() == host.window_id()
                    && popup.native == Some(native)
                    && finish_mount.is_current()
                {
                    popup.pending_reveal = None;
                }
            },
        );
        if let Some(popup) = self.mkmacro_children.editor.popup.as_mut() {
            popup.pending_reveal = Some(delivery);
        }
    }

    fn mkmacro_prefers_popout(&self) -> bool {
        UtilityToolKey::parse(KEY).ok().is_some_and(|key| {
            self.utility_presentations.preference(key)
                == Some(multi_launcher::settings::RememberedPresentation::Popout)
        })
    }

    pub(super) fn open_mkmacro(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.mkmacro_open_allowed() {
            return;
        }
        self.open_mkmacro_destination(None, window, cx);
    }

    pub(super) fn mkmacro_open_allowed(&self) -> bool {
        !(self.restart_admission.is_fenced() || self.plugin_membership_uncertain
            || self.plugin_membership_pending == Some(multi_launcher::settings::PluginMembershipTarget::MkMacro)
            || self.enabled_plugins.as_ref().is_some_and(|plugins| !plugins.contains("mkmacro")))
    }

    fn open_mkmacro_destination(&mut self, inbox: Option<inbox::Request>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(view) = self
            .mkmacro
            .as_ref()
            .filter(|view| view.read(cx).open)
            .cloned()
        {
            if view.read(cx).popout {
                if let Some(request) = inbox {
                    let request = Rc::new(request);
                    let origin = request.clone();
                    return self.reveal_hosted_popup_if_with_guard::<Manager>(window, cx, false, None,
                        move |root, cx| origin.current(root, cx), move |view, window, cx| {
                            if view.finish_inbox_open(&request, window, cx) { view.focus_host(window, cx); }
                        });
                }
                return self.reveal_hosted_popup_if::<Manager>(
                    window, cx,
                    |root, _| root.mkmacro_open_allowed(),
                    |view, window, cx| view.focus_host(window, cx),
                );
            } else if let Some(mount) = self.sync_mkmacro_workspace_mount(cx) {
                self.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
                return inbox.is_none_or(|request| {
                    self.floating_workspace.focused_window() == Some(FLOATING_KEY)
                        && view.update(cx, |view, cx| view.select_inbox_macro(&request, window, cx))
                });
            }
            return false;
        }
        let root = cx.weak_entity();
        let admission = self.restart_admission.clone();
        let directory = self.app_data_root.path().to_path_buf();
        let prior_selection = self
            .mkmacro
            .as_ref()
            .and_then(|view| view.read(cx).selected);
        let native = self.native_window;
        let property_presentation = properties_presentation::Presentation::load(self.settings_path.clone());
        let playback_lifetime = self.mkmacro_playback.lifetime.clone();
        let view = cx.new(|cx| Manager::new(root, playback_lifetime, admission, native, property_presentation, window, cx));
        self.mkmacro = Some(view.clone());
        view.update(cx, |view, cx| {
            view.selected = if inbox.is_some() { None } else { prior_selection };
            view.load(directory, inbox, window, cx);
        });
        if let Some(mount) = self.sync_mkmacro_workspace_mount(cx) {
            self.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
        }
        cx.notify();
        view.read(cx).pending.is_some() && self.floating_workspace.focused_window() == Some(FLOATING_KEY)
    }

    // Shutdown recovery has no originating Search window or menu receipt.
    fn reveal_blocking_mkmacro_popup(&mut self, view: &Entity<Manager>, cx: &mut Context<Self>) -> bool {
        let (Some(popup), Some(source)) = (&self.mkmacro_popup, self.native_window) else {
            return false;
        };
        let Some(native) = popup.native else {
            return false;
        };
        let host = popup.window;
        let mount = view.read(cx).mount.clone();
        if !view.read(cx).mounted(host.window_id(), true)
            || view.read(cx).rehosting
            || current_foreground_identity() != Some(source.identity)
        {
            return false;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return false;
        };
        let admission = self.restart_admission.clone();
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let view = view.downgrade();
        let worker_mount = mount.clone();
        cx.spawn(async move |_, cx| {
            let activated = cx
                .background_executor()
                .spawn(async move {
                    let guard = AtomicU64::new(1);
                    activate_for_secondary_window_if(
                        &guard,
                        1,
                        native,
                        Some(source.identity),
                        &|| {
                            worker_mount.is_current()
                                && !admission.is_fenced()
                                && json_utility::native_host_current(
                                    &visibility,
                                    revision,
                                    Some(source),
                                    false,
                                )
                        },
                    )
                })
                .await;
            if activated && let Some(view) = view.upgrade() {
                let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                    if view.live(&mount, window)
                        && current_foreground_identity() == Some(native.identity)
                    {
                        view.focus_host(window, cx);
                    }
                });
            }
            drop(permit);
        })
        .detach();
        true
    }

    pub(super) fn block_mkmacro_close(&mut self, cx: &mut Context<Self>) {
        self.restart_status = Some(match playback::shutdown_block_reason(&self.mkmacro_playback.lifetime) {
            Ok(Some(reason)) => format!("Resolve MkMacro before closing: {reason}."),
            Err(error) => format!("Could not check MkMacro state before closing: {error}"),
            Ok(None) => "Finish closing Mouse/Keyboard Macros before continuing.".into(),
        });
        if let Some(view) = self.mkmacro.clone() {
            view.update(cx, |view, cx| {
                let _ = view.allow_close(cx);
            });
            if view.read(cx).popout {
                self.reveal_blocking_mkmacro_popup(&view, cx);
            } else if self.sync_mkmacro_workspace_mount(cx).is_some() {
                self.floating_workspace.raise(FLOATING_KEY);
            }
        }
        cx.notify();
    }

    #[inline(never)]
    pub(super) fn focus_mkmacro_dock(
        &mut self,
        receipt: &utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.mkmacro.as_ref().cloned() else {
            return false;
        };
        if !self.utility_destination_current(
            utility_mount::UtilityKind::MkMacro,
            receipt,
            window.window_handle().window_id(),
            cx,
        ) || self.sync_mkmacro_workspace_mount(cx).is_none()
            || !self.floating_workspace.raise(FLOATING_KEY)
        {
            return false;
        }
        let focused = view.update(cx, |view, cx| {
            view.focus.focus(window, cx);
            view.focus.is_focused(window)
        });
        cx.notify();
        focused
    }
}

fn recording_review_auto_open_authority(
    manager: ForegroundIdentity,
    root: Option<ForegroundIdentity>,
    foreground: Option<ForegroundIdentity>,
) -> Option<bool> {
    if foreground == Some(manager) {
        Some(true)
    } else if root.is_some() && foreground == root {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Child, DescriptionReceipt, MkAction, MkDelayMode, MkDelayPayload, MkMacroDocument, MkStep,
        RefreshReceipt, action_edit_matches, add_macro, assign_macro_description, assign_macro_folder, current_provider,
        displayed_folder_name, folder_choices, folder_groups, macro_belongs_to_folder,
        macro_matches_query, opener, update_delay,
    };
    use multi_launcher::mkmacro::MkMacroFolder;
    use std::sync::Arc;

    #[::core::prelude::v1::test]
    fn close_prompt_requires_editor_resolution_before_saving() {
        let editor = Child::Editor { editor: 7, step: Some(12) };
        assert!(!super::close_prompt_can_save(editor, true));
        assert!(!super::close_prompt_can_save(editor, false));
        assert!(super::close_prompt_can_save(Child::None, true));
        assert!(super::close_prompt_can_save(Child::Catalog, true));
        assert!(!super::close_prompt_can_save(Child::None, false));
    }

    #[::core::prelude::v1::test]
    fn close_prompt_receipt_rejects_dismissed_and_reopened_prompts() {
        let shown = Arc::new(());
        let reopened = Arc::new(());
        assert!(super::close_prompt_current(true, &shown, &shown));
        assert!(!super::close_prompt_current(false, &shown, &shown));
        assert!(!super::close_prompt_current(true, &shown, &reopened));
    }

    #[test]
    fn recording_review_auto_open_only_activates_from_its_manager() {
        let manager = super::ForegroundIdentity { hwnd: 1, process_id: 10, thread_id: 20 };
        let root = super::ForegroundIdentity { hwnd: 2, process_id: 10, thread_id: 20 };
        let unrelated = super::ForegroundIdentity { hwnd: 3, process_id: 99, thread_id: 100 };

        assert_eq!(super::recording_review_auto_open_authority(manager, Some(root), Some(manager)), Some(true));
        assert_eq!(super::recording_review_auto_open_authority(manager, Some(root), Some(root)), Some(false));
        assert_eq!(super::recording_review_auto_open_authority(manager, Some(root), Some(unrelated)), None);
        assert_eq!(super::recording_review_auto_open_authority(manager, Some(root), None), None);
    }


    #[test]
    fn mkmacro_close_editor_restores_only_a_retained_catalog() {
        let add = Child::Editor { editor: 1, step: None };
        let direct = Child::Editor { editor: 2, step: Some(5) };
        assert_eq!(add.after_dismissal(true), Child::Catalog);
        assert_eq!(direct.after_dismissal(true), Child::Catalog);
        assert_eq!(direct.after_dismissal(false), Child::None);
        assert_eq!(Child::Catalog.after_dismissal(false), Child::None);
    }

    #[::core::prelude::v1::test]
    fn mkmacro_capture_allows_only_press_and_hotkey_conversions() {
        use multi_launcher::mkmacro::MkKey;
        let key = MkAction::KeyPress(MkKey::Enter);
        let chord = MkAction::Hotkey(vec![MkKey::Control, MkKey::Enter]);
        assert!(action_edit_matches(&key, &chord));
        assert!(action_edit_matches(&chord, &key));
        for edge in [MkAction::KeyDown(MkKey::Enter), MkAction::KeyUp(MkKey::Enter)] {
            assert!(!action_edit_matches(&edge, &chord));
            assert!(!action_edit_matches(&key, &edge));
        }
    }

    #[test]
    fn mkmacro_legacy_annotation_apply_requires_the_exact_saved_action() {
        assert!(action_edit_matches(&MkAction::Else, &MkAction::Else));
        assert!(action_edit_matches(&MkAction::EndIf, &MkAction::EndIf));
        assert!(!action_edit_matches(&MkAction::Else, &MkAction::EndIf));
        assert!(!action_edit_matches(&MkAction::Else, &MkAction::Break));
        assert!(action_edit_matches(
            &MkAction::Delay(MkDelayPayload { fixed_ms: 10, ..Default::default() }),
            &MkAction::Delay(MkDelayPayload { fixed_ms: 20, ..Default::default() }),
        ));
    }

    #[test]
    fn mkmacro_watch_completion_cannot_replace_a_newer_save_or_publication() {
        let epoch = Arc::new(());
        let published = Arc::new(MkMacroDocument::default());
        let refresh = RefreshReceipt {
            epoch: epoch.clone(),
            publication: published.clone(),
        };
        assert!(refresh.is_current(&epoch, &published));
        assert!(!refresh.is_current(&Arc::new(()), &published));
        assert!(!refresh.is_current(&epoch, &Arc::new(published.as_ref().clone())));
    }

    #[test]
    fn mkmacro_description_receipt_rejects_replacement_selection_and_preserves_exact_text() {
        let mut document = MkMacroDocument::default();
        let first = add_macro(&mut document).unwrap();
        let replacement = add_macro(&mut document).unwrap();
        let epoch = Arc::new(());
        let receipt = DescriptionReceipt {
            macro_id: first,
            epoch: epoch.clone(),
        };
        assert!(receipt.is_current(Some(first), &epoch));
        assert!(!receipt.is_current(Some(replacement), &Arc::new(())));

        let text = "Árbol λ\nSecond identity line";
        assert!(assign_macro_description(&mut document, first, text));
        assert_eq!(document.macros[0].description, text);
        assert!(document.macros[1].description.is_empty());
    }

    #[test]
    fn mkmacro_folder_choices_assignment_and_sidebar_grouping_preserve_stock_order() {
        let mut document = MkMacroDocument::default();
        document.folders = vec![
            MkMacroFolder {
                id: 61,
                name: "First".into(),
            },
            MkMacroFolder {
                id: 62,
                name: "Destination fixture folder".into(),
            },
            MkMacroFolder {
                id: 63,
                name: "Empty".into(),
            },
        ];
        let selected = add_macro(&mut document).unwrap();
        let witness = add_macro(&mut document).unwrap();
        let dangling = add_macro(&mut document).unwrap();
        document.macros[0].name = "Identity fixture".into();
        document.macros[0].description = "Árbol λ\nSecond identity line".into();
        document.macros[0].steps.push(MkStep {
            id: 8,
            enabled: true,
            breakpoint: false,
            repeat: 2,
            delay_after_ms: 25,
            on_error: Default::default(),
            metadata: Default::default(),
            action: MkAction::Delay(MkDelayPayload::default()),
        });
        document.macros[1].name = "Witness".into();
        document.macros[2].name = "Dangling membership".into();
        document.macros[2].folder_id = Some(999);

        let choices = folder_choices(&document);
        assert_eq!(
            choices.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [None, Some(61), Some(62), Some(63)]
        );
        let groups = folder_groups(&document);
        assert_eq!(
            groups.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            [Some(61), Some(62), Some(63), None]
        );
        assert!(!macro_belongs_to_folder(
            &document,
            &document.macros[0],
            Some(62)
        ));
        assert!(assign_macro_folder(&mut document, selected, Some(62)));
        assert!(macro_belongs_to_folder(
            &document,
            &document.macros[0],
            Some(62)
        ));
        assert!(macro_belongs_to_folder(
            &document,
            &document.macros[1],
            None
        ));
        assert!(macro_belongs_to_folder(
            &document,
            &document.macros[2],
            None
        ));
        assert_eq!(
            displayed_folder_name(&document, &document.macros[2]),
            "Unfiled"
        );
        assert_eq!(document.macros[0].steps[0].repeat, 2);
        assert_eq!(
            document.macros[0].description,
            "Árbol λ\nSecond identity line"
        );
        assert_eq!(document.macros[1].id, witness);
        assert_eq!(document.macros[2].id, dangling);
        assert!(macro_matches_query(&document.macros[0], "árbol"));
        assert!(!macro_matches_query(
            &document.macros[0],
            "Destination fixture folder"
        ));
        assert!(!assign_macro_folder(&mut document, selected, Some(999)));
        assert!(!assign_macro_folder(&mut document, u64::MAX, Some(62)));
    }

    #[test]
    fn mkmacro_opener_accepts_only_exact_stock_manager_action() {
        let row = opener("  MKMACRO ").unwrap();
        assert_eq!(row.action, "mkmacro:dialog");
        assert!(current_provider("mkmacro", &row, None, None));
        assert!(opener("mkmacro list").is_none());
        assert!(!current_provider(
            "mkmacro",
            &row,
            Some(&Default::default()),
            None
        ));
        let mut forged = row;
        forged.action = "mkmacro:run:1".into();
        assert!(!current_provider("mkmacro", &forged, None, None));
    }

    #[test]
    fn delay_mode_switch_keeps_valid_edits_and_rejects_partial_inactive_ranges() {
        let random = update_delay(
            MkDelayPayload::default(),
            MkDelayMode::RandomRange,
            ["148", "35", "75"],
        )
        .unwrap();
        assert_eq!(random.fixed_ms, 148);
        let fixed = update_delay(random, MkDelayMode::Fixed, ["90", "50", "75"]).unwrap();
        assert_eq!((fixed.fixed_ms, fixed.minimum_ms, fixed.maximum_ms), (90, 50, 75));
        for values in [["90", "12", ""], ["90", "99", "30"], ["90", "0", "86400001"]] {
            let kept = update_delay(fixed.clone(), MkDelayMode::Fixed, values).unwrap();
            assert_eq!(kept, fixed);
        }
    }

    #[test]
    fn mkmacro_new_and_delay_are_draft_only_and_preserve_inactive_fields() {
        let baseline = MkMacroDocument::default();
        let mut draft = baseline.clone();
        let first = add_macro(&mut draft).unwrap();
        let second = add_macro(&mut draft).unwrap();
        assert_ne!(first, second);
        assert!(baseline.macros.is_empty());
        let delay = update_delay(
            MkDelayPayload::default(),
            MkDelayMode::Fixed,
            ["750", "garbage", ""],
        )
        .unwrap();
        let random =
            update_delay(delay, MkDelayMode::RandomRange, ["garbage", "25", "50"]).unwrap();
        assert_eq!(
            (random.fixed_ms, random.minimum_ms, random.maximum_ms),
            (750, 25, 50)
        );
        assert!(update_delay(random, MkDelayMode::RandomRange, ["", "51", "50"]).is_err());
    }
}
