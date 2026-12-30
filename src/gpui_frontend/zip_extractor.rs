//! Retained Windows ZIP catalog and extraction preview.
mod floating;
mod layout;
mod jump;
mod create;
pub(super) use floating::{KEY as FLOATING_KEY, DEFAULT_SIZE, MIN_SIZE, MAX_SIZE, render_current_frame};
use super::*;
use super::utility_host::ColdUtilityOrigin;
use super::downloads_triage::InspectReceipt;
use gpui_kit::EntityInputHandler;
use multi_launcher::archive::create::{ArchiveCreateSession, CreateRevision};
use multi_launcher::archive::{ArchiveCatalog, ArchiveEntryId, EntryKind, SelectionTarget};
use multi_launcher::archive::extract::{
    ArchiveExtractSession, ExtractAcknowledgement, ExtractPreview, ExtractPreviewId, ExtractRevision,
    ExtractSnapshot, suggested_extract_destination,
};
use multi_launcher::commands::ZipExtractorCommand;
use multi_launcher::file_transfer::EntrySnapshot;
use multi_launcher::plugin::Plugin;
use std::time::Instant;

pub(super) const WAIT: &str = "Wait for ZIP Extractor to finish.";
const MAX_DESTINATION_BYTES: usize = 128 * 1024;
const MAX_FILTER_BYTES: usize = 1024;
const PROGRESS_REFRESH_INTERVAL: Duration = Duration::from_millis(120);

pub(super) fn current_provider(query: &str, action: &Action, enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>) -> bool {
    matches!(parse_action(action), Ok(Command::ZipExtractor(ZipExtractorCommand::Open)))
        && action.args.is_none()
        && search_providers::search_routed(
            [&multi_launcher::plugins::zip_extractor::ZipExtractorPlugin as &dyn Plugin], query, enabled, capabilities,
        ).into_iter().any(|(name, row)| name == "zip_extractor" && row == *action)
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Mode { Extract, Create }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Picker { Archive, Destination, CreateFiles, CreateFolder, CreateOutput }

impl Picker {
    fn mode(self) -> Mode {
        match self {
            Self::Archive | Self::Destination => Mode::Extract,
            Self::CreateFiles | Self::CreateFolder | Self::CreateOutput => Mode::Create,
        }
    }
}

enum Picked {
    Archive(PathBuf),
    Destination(PathBuf),
    CreateSources(Vec<PathBuf>),
    CreateOutput(PathBuf),
}

enum ArchiveOpen {
    Path(PathBuf),
    Observed { entry: EntrySnapshot, suggestion: Option<PathBuf> },
}

struct Inputs {
    filter: Entity<InputState>,
    destination: Entity<InputState>,
}

struct PreparedInputs {
    inputs: Inputs,
    filter: InputTransferReceipt,
    destination: InputTransferReceipt,
    members: Vec<create::PreparedMemberInput>,
}

fn new_inputs(window: &mut Window, cx: &mut Context<ZipExtractorView>, filter: SharedString, destination: SharedString) -> Inputs {
    Inputs {
        filter: cx.new(|cx| InputState::new(window, cx).placeholder("Filter catalog names").default_value(filter)),
        destination: cx.new(|cx| InputState::new(window, cx).placeholder("Destination folder").default_value(destination)),
    }
}

#[derive(Default)]
struct CatalogRows {
    catalog: Option<Arc<ArchiveCatalog>>,
    filter: String,
    by_name: bool,
    visible: Arc<Vec<usize>>,
}

impl CatalogRows {
    fn update(&mut self, catalog: &Arc<ArchiveCatalog>, filter: &str, by_name: bool) -> Arc<Vec<usize>> {
        if self.catalog.as_ref().is_some_and(|old| Arc::ptr_eq(old, catalog))
            && self.filter == filter && self.by_name == by_name
        {
            return self.visible.clone();
        }
        let search = filter.trim().to_lowercase();
        let mut visible = Vec::new();
        let entries = catalog.entries();
        if by_name {
            let mut matching: Vec<_> = entries.iter().enumerate().filter_map(|(index, entry)| {
                let name = entry.name().display_lossy().to_lowercase();
                name.contains(&search).then_some((name, index))
            }).collect();
            matching.sort_unstable();
            visible.extend(matching.into_iter().map(|(_, index)| index));
        } else {
            visible.extend(entries.iter().enumerate().filter_map(|(index, entry)| {
                (search.is_empty() || entry.name().display_lossy().to_lowercase().contains(&search)).then_some(index)
            }));
        }
        self.catalog = Some(catalog.clone());
        self.filter = filter.to_owned();
        self.by_name = by_name;
        self.visible = Arc::new(visible);
        self.visible.clone()
    }
}

struct SelectedRows {
    revision: ExtractRevision,
    entries: Arc<HashSet<ArchiveEntryId>>,
    folders: Arc<HashSet<ArchiveEntryId>>,
}

#[derive(Default)]
struct PreviewOutputViewport {
    preview_id: Option<ExtractPreviewId>,
    rows: gpui_kit::UniformListScrollHandle,
    horizontal: ScrollHandle,
    content_width: Pixels,
}

/// A rejected preview has no preview token. Retain its report to distinguish
/// separate attempts with identical contents and retire old controls.
struct PreviewIssuesViewport {
    report: Option<Arc<multi_launcher::archive::PlanReport>>,
    expanded: bool,
    generation: u64,
    focus: FocusHandle,
    toggle_focus: FocusHandle,
    scroll: ScrollHandle,
}

impl PreviewIssuesViewport {
    fn new(cx: &mut App) -> Self {
        Self {
            report: None, expanded: false, generation: 0,
            focus: cx.focus_handle(), toggle_focus: cx.focus_handle(), scroll: ScrollHandle::new(),
        }
    }

    fn matches(&self, report: Option<&Arc<multi_launcher::archive::PlanReport>>) -> bool {
        match (self.report.as_ref(), report) {
            (Some(old), Some(new)) => Arc::ptr_eq(old, new),
            (None, None) => true,
            _ => false,
        }
    }

    fn sync(&mut self, report: Option<&Arc<multi_launcher::archive::PlanReport>>, cx: &mut App) {
        if self.matches(report) { return; }
        let generation = self.generation.wrapping_add(1);
        *self = Self::new(cx);
        self.generation = generation;
        self.report = report.cloned();
    }
}

impl PreviewOutputViewport {
    fn sync(&mut self, preview: Option<&ExtractPreview>) {
        let preview_id = preview.map(|preview| preview.id);
        if self.preview_id == preview_id {
            return;
        }

        self.preview_id = preview_id;
        self.rows = gpui_kit::UniformListScrollHandle::new();
        self.horizontal = ScrollHandle::new();
        self.content_width = preview
            .map(|preview| layout::preview_output_content_width(&preview.outputs))
            .unwrap_or(px(0.0));
    }
}

pub(super) struct ZipExtractorView {
    pub(super) open: bool,
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) native: Option<NativeWindow>,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    pub(super) presentation_error: Option<String>,
    pub(super) geometry_error: Option<String>,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) admission: Arc<RestartAdmission>,
    host: AnyWindowHandle,
    visibility: RootVisibility,
    owner: utility_mount::MountOwner,
    session: ArchiveExtractSession,
    creation: ArchiveCreateSession,
    create_draft: create::Draft,
    mode: Mode,
    mode_epoch: u64,
    jump: jump::Paint,
    permit: Option<EffectPermit>,
    source: Option<PathBuf>,
    suggestion_source: Option<PathBuf>,
    destination: Option<PathBuf>,
    acknowledged: Option<ExtractAcknowledgement>,
    inputs: Inputs,
    input_host: WindowId,
    prepared: Option<PreparedInputs>,
    subscriptions: Vec<Subscription>,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    picker: Option<Picker>,
    picker_attempt: u64,
    sort_by_name: bool,
    rows: CatalogRows,
    selected_rows: Option<SelectedRows>,
    catalog_scroll: gpui_kit::UniformListScrollHandle,
    body_scroll: ScrollHandle,
    output_focus: FocusHandle,
    output_viewport: PreviewOutputViewport,
    issue_viewport: PreviewIssuesViewport,
    message: Option<String>,
}

impl ZipExtractorView {
    fn new(window: &mut Window, cx: &mut Context<Self>, root: WeakEntity<RootWindow>,
        native: Option<NativeWindow>, visibility: RootVisibility, admission: Arc<RestartAdmission>,
        profile: multi_launcher::platform::app_data::AppDataRoot) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let host = window.window_handle();
        let mut view = Self {
            open: true, root, native, popout: false, rehosting: false, presentation_error: None, geometry_error: None,
            mount, admission, host, visibility, owner, session: ArchiveExtractSession::new(profile),
            creation: ArchiveCreateSession::default(), create_draft: create::Draft::default(),
            mode: Mode::Extract, mode_epoch: 0, jump: Default::default(),
            permit: None, source: None, suggestion_source: None, destination: None, acknowledged: None,
            inputs: new_inputs(window, cx, "".into(), "".into()),
            input_host: host.window_id(), prepared: None, subscriptions: Vec::new(), focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(), picker: None, picker_attempt: 0, sort_by_name: false,
            rows: CatalogRows::default(), selected_rows: None, catalog_scroll: Default::default(),
            body_scroll: ScrollHandle::new(), output_focus: cx.focus_handle(),
            output_viewport: PreviewOutputViewport::default(), issue_viewport: PreviewIssuesViewport::new(cx), message: None,
        };
        view.subscribe_inputs(cx);
        view
    }

    fn subscribe_inputs(&mut self, cx: &mut Context<Self>) {
        self.subscriptions = vec![
            cx.subscribe(&self.inputs.filter, |_, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
            }),
            cx.subscribe(&self.inputs.destination, |this, _, event: &InputEvent, cx| {
                if !matches!(event, InputEvent::Change) || this.rehosting || !this.open || this.mode != Mode::Extract { return; }
                let text = this.inputs.destination.read(cx).value();
                if this.destination.as_ref().is_some_and(|path| path.to_string_lossy() == text.as_str()) { return; }
                if text.len() > MAX_DESTINATION_BYTES {
                    this.set_destination(None);
                    this.message = Some("The destination folder path is too long.".to_owned());
                } else {
                    let path = (!text.trim().is_empty()).then(|| PathBuf::from(text.as_str()));
                    this.set_destination(path);
                }
                cx.notify();
            }),
        ];
    }

    pub(super) fn host_close_blocked(&self) -> bool { self.rehosting || self.picker.is_some() }
    pub(super) fn host_close_blocked_for_transfer(&self) -> bool { !self.open || self.picker.is_some() || self.admission.is_fenced() }
    pub(super) fn busy(&self) -> bool { self.picker.is_some() || self.operation_busy() }
    fn operation_busy(&self) -> bool { self.session.busy() || self.creation.busy() }

    fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.busy() || self.mode == mode { return; }
        self.mode = mode;
        self.mode_epoch = self.mode_epoch.wrapping_add(1);
        self.message = None;
        cx.notify();
    }
    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.popout == popout && self.mount.is_current() && self.host.window_id() == id
    }
    pub(super) fn replace_mount(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, cx: &mut Context<Self>) {
        self.jump = Default::default();
        self.mount = self.owner.attach();
        self.host = host;
        self.native = native;
        self.focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        self.output_focus = cx.focus_handle();
        self.issue_viewport.focus = cx.focus_handle();
        self.issue_viewport.toggle_focus = cx.focus_handle();
    }
    pub(super) fn prepare_editor_transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let inputs = new_inputs(window, cx, self.inputs.filter.read(cx).value(), self.inputs.destination.read(cx).value());
        let filter = self.inputs.filter.read(cx).preflight_transfer_to(inputs.filter.read(cx)).map_err(transfer_error)?;
        let destination = self.inputs.destination.read(cx).preflight_transfer_to(inputs.destination.read(cx)).map_err(transfer_error)?;
        let members = self.create_draft.prepare_transfer(window, cx)?;
        self.prepared = Some(PreparedInputs { inputs, filter, destination, members });
        Ok(())
    }
    pub(super) fn commit_editor_transfer(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let prepared = self.prepared.take().ok_or_else(|| "The ZIP Extractor input transfer was superseded.".to_owned())?;
        let filter = self.inputs.filter.read(cx).validate_transfer_to(prepared.inputs.filter.read(cx), prepared.filter).map_err(transfer_error)?;
        let destination = self.inputs.destination.read(cx).validate_transfer_to(prepared.inputs.destination.read(cx), prepared.destination).map_err(transfer_error)?;
        let members = self.create_draft.validate_transfer(prepared.members, cx)?;
        self.inputs.filter.update(cx, |source, cx| prepared.inputs.filter.update(cx, |target, cx| target.apply_prevalidated_transfer_from(source, filter, cx))).map_err(transfer_error)?;
        self.inputs.destination.update(cx, |source, cx| prepared.inputs.destination.update(cx, |target, cx| target.apply_prevalidated_transfer_from(source, destination, cx))).map_err(transfer_error)?;
        self.inputs = prepared.inputs;
        self.create_draft.commit_transfer(members, cx)?;
        self.input_host = self.host.window_id();
        self.subscribe_inputs(cx);
        Ok(())
    }
    pub(super) fn finish_rehost(&mut self, value: bool) {
        self.rehosting = value;
        if !value { self.prepared = None; }
    }
    pub(super) fn focus_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_mounted_in(window.window_handle().window_id(), self.popout) { self.focus.focus(window, cx); }
    }
    pub(super) fn focus_dock_destination(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.focus_host(window, cx);
        self.focus.is_focused(window)
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open && (self.focus.contains_focused(window, cx)
            || self.output_focus.contains_focused(window, cx)
            || self.issue_viewport.focus.is_focused(window)
            || self.issue_viewport.toggle_focus.is_focused(window)
            || (!self.popout && self.resize_focus.is_focused(window)))
    }
    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.is_mounted_in(window.window_handle().window_id(), self.popout) && !self.rehosting
            && !self.admission.is_fenced() && window.is_window_active() && !window.has_active_dialog(cx)
            && self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)
                && json_utility::native_host_current(&self.visibility, self.visibility.request_revision.load(Ordering::Acquire), Some(native), self.popout))
            && (self.popout || self.root.upgrade().is_some_and(|root| root.read(cx).external_owner_is_current(window.focused(cx).as_ref(), window, cx)))
    }
    pub(super) fn shutdown(&mut self) {
        self.jump = Default::default();
        self.owner.retire();
        self.open = false;
        self.finish_rehost(false);
        self.acknowledged = None;
        self.session.close();
        self.creation.close();
        self.create_draft = create::Draft::default();
        self.rows = CatalogRows::default();
        self.selected_rows = None;
    }

    fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.host_close_blocked_for_transfer() || !self.current(window, cx) { return; }
        let composing = [&self.inputs.filter, &self.inputs.destination].iter().any(|input| {
            input.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
        }) || self.create_draft.is_composing(window, cx);
        if composing {
            self.presentation_error = Some("Finish entering text before changing windows.".to_owned());
            cx.notify();
            return;
        }
        let gesture = self.native.map(|source| hash_dock::Gesture {
            source, foreground_authorized: true,
            visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
        });
        let target = !self.popout;
        let receipt = self.mount.clone();
        let root = self.root.clone();
        self.rehosting = true;
        self.presentation_error = None;
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| root.start_zip_extractor_rehost(target, gesture, receipt, cx));
        }).detach();
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) || self.picker.is_some() { return; }
        if self.popout {
            let _ = self.root.update(cx, |root, cx| root.drain_zip_extractor_geometry(cx, true));
            self.shutdown();
            window.remove_window();
            return;
        }
        let owned_focus = self.owns_focus(window, cx);
        let focus = self.focus.clone();
        let resize_focus = self.resize_focus.clone();
        let root = self.root.clone();
        let id = cx.entity_id();
        let native = self.native;
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        self.shutdown();
        window.defer(cx, move |window, app| { let _ = root.update(app, |root, cx| {
            let retired = root.zip_extractor_view.as_ref().is_some_and(|view| view.entity_id() == id && !view.read(cx).open);
            if retired {
                root.floating_workspace.unmount(FLOATING_KEY);
                panel_stack::retire(&mut root.panel_stack, Panel::ZipExtractorDialog);
            }
            if owned_focus && retired && root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                && native.is_some_and(|native| root.native_window == Some(native) && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&root.root_visibility, revision, Some(native), false))
                && window.is_window_active() && !window.has_active_dialog(cx) && root.action_sheet.is_none()
                && root.context_favorite_popup.is_none() && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                && window.focused(cx).is_none_or(|current| focus.contains(&current, window) || current == resize_focus)
            {
                root.focus_focused_floating_window(window, cx);
            }
            cx.notify();
        }); });
        cx.notify();
    }

    pub(super) fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>, held: bool) -> bool {
        if !self.owns_focus(window, cx) || !self.current(window, cx) { return false; }
        if !held { self.close(window, cx); }
        true
    }

    fn set_destination(&mut self, path: Option<PathBuf>) {
        if self.destination == path { return; }
        match self.session.set_destination(path.clone()) {
            Ok(()) => { self.destination = path; self.acknowledged = None; self.message = None; }
            Err(message) => self.message = Some(message.to_owned()),
        }
    }

    fn replace_destination(&mut self, path: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.set_destination(path);
        let text = self.destination.as_ref().map_or_else(String::new, |path| path.to_string_lossy().into_owned());
        self.inputs.destination.update(cx, |input, cx| input.set_value(text, window, cx));
    }

    fn begin_open(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        if let Err(message) = self.open_archive(ArchiveOpen::Path(path), window, cx) {
            self.message = Some(message.to_owned());
        }
        cx.notify();
    }

    fn open_archive(&mut self, request: ArchiveOpen, window: &mut Window, cx: &mut Context<Self>) -> Result<(), &'static str> {
        if self.busy() || self.rehosting || !self.is_mounted_in(window.window_handle().window_id(), self.popout) {
            return Err(WAIT);
        }
        let permit = self.admission.admit().ok_or("The launcher is closing.")?;
        let (path, suggestion) = match request {
            ArchiveOpen::Path(path) => {
                self.session.open(path.clone())?;
                let suggestion = (self.suggestion_source.as_ref() != Some(&path))
                    .then(|| suggested_extract_destination(&path).map(Some));
                (path, suggestion)
            }
            ArchiveOpen::Observed { entry, suggestion } => {
                let path = entry.path();
                self.session.open_exact(entry)?;
                let destination = suggestion.or_else(|| suggested_extract_destination(&path).ok());
                (path, Some(Ok(destination)))
            }
        };
        if self.mode != Mode::Extract {
            self.mode = Mode::Extract;
            self.mode_epoch = self.mode_epoch.wrapping_add(1);
        }
        self.message = None;
        self.acknowledged = None;
        if let Some(suggestion) = suggestion {
            match suggestion {
                Ok(destination) => self.replace_destination(destination, window, cx),
                Err(message) => {
                    self.replace_destination(None, window, cx);
                    self.message = Some(message.to_owned());
                }
            }
        }
        self.suggestion_source = Some(path.clone());
        self.source = Some(path);
        self.start_poll(permit, cx);
        cx.notify();
        Ok(())
    }

    fn prefill_basis(&self) -> (u64, ExtractRevision, CreateRevision) {
        (self.mode_epoch, self.session.snapshot().revision, self.creation.snapshot().revision)
    }

    fn begin_preview(&mut self, revision: ExtractRevision, cx: &mut Context<Self>) {
        let Some(permit) = self.admission.admit() else { return; };
        match self.session.preview(revision) {
            Ok(()) => {
                self.acknowledged = None;
                self.message = None;
                self.start_poll(permit, cx);
            }
            Err(message) => self.message = Some(message.to_owned()),
        }
        cx.notify();
    }

    fn set_reviewed(&mut self, preview: ExtractPreviewId, reviewed: bool, cx: &mut Context<Self>) {
        if self.busy() { return; }
        if reviewed {
            match self.session.acknowledge(preview) {
                Ok(acknowledgement) => { self.acknowledged = Some(acknowledgement); self.message = None; }
                Err(error) => self.message = Some(error.to_owned()),
            }
        } else if self.acknowledged.is_some_and(|acknowledgement| acknowledgement.matches(preview)) {
            self.acknowledged = None;
        }
        cx.notify();
    }

    fn begin_extract(&mut self, preview: ExtractPreviewId, cx: &mut Context<Self>) {
        if self.busy() { return; }
        let Some(acknowledged) = self.acknowledged.filter(|ack| ack.matches(preview)) else { return; };
        let live_destination = self.inputs.destination.read(cx).value();
        if !self.destination.as_ref().is_some_and(|path| path.to_string_lossy() == live_destination.as_str()) {
            self.acknowledged = None;
            self.message = Some("The destination changed. Build and review a new preview.".to_owned());
            cx.notify();
            return;
        }
        let Some(permit) = self.admission.admit() else { return; };
        self.acknowledged = None;
        match self.session.confirm(acknowledged) {
            Ok(()) => {
                self.source = None;
                self.rows = CatalogRows::default();
                self.selected_rows = None;
                self.message = None;
                self.start_poll(permit, cx);
            }
            Err(error) => self.message = Some(error.to_owned()),
        }
        cx.notify();
    }

    fn start_poll(&mut self, permit: EffectPermit, cx: &mut Context<Self>) {
        self.permit = Some(permit);
        let weak = cx.weak_entity();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let mut last_refresh = Instant::now();
            loop {
                cx.background_executor().timer(Duration::from_millis(32)).await;
                let active = weak.update(cx, |view, cx| {
                    let extracted = view.session.poll();
                    let created = view.creation.poll();
                    let busy = view.operation_busy();
                    if extracted || created || (view.open && busy && last_refresh.elapsed() >= PROGRESS_REFRESH_INTERVAL) {
                        last_refresh = Instant::now();
                        cx.notify();
                    }
                    if !busy { view.permit = None; }
                    busy
                }).unwrap_or(false);
                if !active {
                    let _ = root.update(cx, |root, cx| {
                        if root.zip_extractor_view.as_ref().is_some_and(|view| view.read(cx).busy()) { return; }
                        if root.launcher_search_error.as_deref() == Some(WAIT) { root.launcher_search_error = None; }
                        if root.restart_status.as_deref() == Some(WAIT) { root.restart_status = None; }
                        cx.notify();
                    });
                    break;
                }
            }
        }).detach();
    }

    fn choose(&mut self, kind: Picker, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || kind.mode() != self.mode || !self.current(window, cx) { return; }
        let Some(native) = checked_active_dialog_owner(window).ok().flatten().filter(|native| Some(*native) == self.native) else {
            self.message = Some("Activate ZIP Extractor before opening a picker.".to_owned());
            cx.notify();
            return;
        };
        let Some(permit) = self.admission.admit() else { return; };
        self.picker_attempt = self.picker_attempt.wrapping_add(1);
        let attempt = self.picker_attempt;
        self.picker = Some(kind);
        let mode_epoch = self.mode_epoch;
        let extract_basis = (kind.mode() == Mode::Extract)
            .then(|| (self.session.snapshot().revision, self.inputs.destination.read(cx).value()));
        let create_basis = (kind.mode() == Mode::Create).then(|| self.creation.snapshot().revision);
        let host = self.host;
        let popout = self.popout;
        let mount = self.mount.clone();
        let worker_mount = mount.clone();
        let visibility = self.visibility.clone();
        let admission = self.admission.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let task = cx.background_executor().spawn(async move {
            if !worker_mount.is_current() || admission.is_fenced() || current_foreground_identity() != Some(native.identity)
                || !json_utility::native_host_current(&visibility, revision, Some(native), popout) { return None; }
            match kind {
                Picker::Archive => picker.add_filter("ZIP archives", &["zip"]).pick_file().map(Picked::Archive),
                Picker::Destination => picker.pick_folder().map(Picked::Destination),
                Picker::CreateFiles => picker.pick_files().map(Picked::CreateSources),
                Picker::CreateFolder => picker.pick_folder().map(|path| Picked::CreateSources(vec![path])),
                Picker::CreateOutput => picker.add_filter("ZIP archives", &["zip"]).set_file_name("archive.zip")
                    .save_file().map(Picked::CreateOutput),
            }
        });
        let weak = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let selected = task.await;
            let Some(view) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if view.picker_attempt != attempt || view.picker != Some(kind) { return; }
                view.picker = None;
                let current = mount.is_current() && mount.matches(&view.mount) && view.native == Some(native)
                    && json_utility::native_host_current(&view.visibility, revision, Some(native), popout)
                    && view.mode_epoch == mode_epoch && view.mode == kind.mode() && view.current(window, cx)
                    && extract_basis.as_ref().is_none_or(|(snapshot, destination)| {
                        view.session.snapshot().revision == *snapshot && view.inputs.destination.read(cx).value() == *destination
                    })
                    && create_basis.is_none_or(|snapshot| view.creation.snapshot().revision == snapshot);
                if current && let Some(selected) = selected {
                    match selected {
                        Picked::Archive(path) => view.begin_open(path, window, cx),
                        Picked::Destination(path) => view.replace_destination(Some(path), window, cx),
                        Picked::CreateSources(paths) => {
                            if let Some(basis) = create_basis { view.add_create_sources(basis, paths, cx); }
                        }
                        Picked::CreateOutput(path) => {
                            if let Some(basis) = create_basis { view.message = view.creation.set_output(basis, path).err(); }
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

fn transfer_error(error: TextareaTransferError) -> String {
    match error {
        TextareaTransferError::CompositionActive => "Finish entering text before changing windows.",
        _ => "The ZIP Extractor input changed during the window move. Try again.",
    }.to_owned()
}

impl RootWindow {
    fn zip_open_origin_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.restart_admission.is_fenced() && !window.has_active_dialog(cx) && window.is_window_active()
            && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            && self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity))
    }

    fn zip_extractor_workspace(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(Entity<ZipExtractorView>, bool), &'static str> {
        if self.zip_extractor_retiring.iter().any(|window| window.native_window.is_none_or(native_window_is_valid))
            || self.zip_extractor_view.as_ref().is_some_and(|view| !view.read(cx).open && view.read(cx).busy())
            || (self.zip_extractor_popup.is_some() && self.zip_extractor_view.as_ref().is_none_or(|view| !view.read(cx).open))
        {
            return Err(WAIT);
        }
        if let Some(view) = self.zip_extractor_view.as_ref().filter(|view| view.read(cx).open) {
            return Ok((view.clone(), false));
        }
        let root = cx.weak_entity();
        let native = self.native_window;
        let visibility = self.root_visibility.clone();
        let admission = self.restart_admission.clone();
        let profile = self.app_data_root.clone();
        let view = cx.new(|cx| ZipExtractorView::new(window, cx, root, native, visibility, admission, profile));
        self.zip_extractor_view = Some(view.clone());
        self.query_history.reset();
        Ok((view, true))
    }

    fn present_zip_extractor(&mut self, view: &Entity<ZipExtractorView>, fresh: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.raise_zip_extractor_workspace(window, cx);
        let key = multi_launcher::settings::UtilityToolKey::parse("zip-extractor").ok();
        if fresh && key.and_then(|key| self.utility_presentations.preference(key)) == Some(multi_launcher::settings::RememberedPresentation::Popout)
            && let Some(native) = self.native_window
        {
            let (mount, focus) = view.update(cx, |view, cx| {
                view.rehosting = true;
                view.focus.focus(window, cx);
                (view.mount.clone(), view.focus.clone())
            });
            let origin = ColdUtilityOrigin { host: window.window_handle(), native, focus,
                revision: self.root_visibility.request_revision.load(Ordering::Acquire) };
            let root = cx.weak_entity();
            cx.spawn(async move |_, cx| {
                let _ = root.update(cx, |root, cx| root.start_zip_extractor_cold_rehost(mount, origin, cx));
            }).detach();
        }
        cx.notify();
    }

    pub(super) fn open_zip_extractor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.zip_open_origin_current(window, cx) { return; }
        if self.zip_extractor_popup.is_some() {
            self.reveal_zip_extractor_popup(window, cx);
            return;
        }
        match self.zip_extractor_workspace(window, cx) {
            Ok((view, fresh)) => self.present_zip_extractor(&view, fresh, window, cx),
            Err(error) => { self.launcher_search_error = Some(error.into()); cx.notify(); }
        }
    }

    pub(super) fn open_zip_extractor_from_downloads(
        &mut self, receipt: InspectReceipt, suggestion: Option<PathBuf>,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if !self.zip_open_origin_current(window, cx) || !self.triage_zip_receipt_is_current(&receipt, cx) {
            return Err("The selected ZIP is no longer current.");
        }
        let (view, fresh) = self.zip_extractor_workspace(window, cx)?;
        if view.read(cx).busy() || view.read(cx).rehosting {
            return Err(WAIT);
        }
        let request = ArchiveOpen::Observed { entry: receipt.entry.clone(), suggestion };
        if self.zip_extractor_popup.is_some() {
            let basis = view.read(cx).prefill_basis();
            let scheduled = self.handoff_to_zip_extractor_popup(window, cx,
                move |root, app| root.triage_zip_receipt_is_current(&receipt, app),
                move |view, window, cx| {
                    let contexts = window.context_stack();
                    if view.prefill_basis() != basis
                        || checked_native_window(window).ok().flatten() != view.native
                        || context_stack_has_primary(&contexts, "PopupMenu")
                        || context_stack_has_primary(&contexts, "Dialog")
                        || context_stack_has_primary(&contexts, "AlertDialog")
                    {
                        return;
                    }
                    if let Err(error) = view.open_archive(request, window, cx) {
                        view.message = Some(error.to_owned());
                    }
                    view.focus_host(window, cx);
                });
            return scheduled.then_some(()).ok_or("The existing ZIP Extractor window is unavailable.");
        }
        view.update(cx, |view, cx| view.open_archive(request, window, cx))?;
        self.present_zip_extractor(&view, fresh, window, cx);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{layout, PreviewOutputViewport};
    use super::gpui::{point, px};
    use multi_launcher::archive::{EntryKind, SelectionTarget};
    use multi_launcher::archive::create::{ArchiveCreateSession, CreationPhase};
    use multi_launcher::archive::extract::{ArchiveExtractSession, suggested_extract_destination};
    use multi_launcher::downloads_triage::{is_zip, scan_profile};
    use multi_launcher::file_operations::ScanCancellation;
    use multi_launcher::platform::app_data::AppDataRoot;
    use std::{fs, io::{Read, Write}, os::windows::ffi::OsStrExt, path::PathBuf, thread, time::{Duration, Instant, SystemTime}};
    use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

    pub(super) fn settle(session: &mut ArchiveExtractSession) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while session.busy() {
            assert!(Instant::now() < deadline, "ZIP preparation worker did not retire");
            session.poll();
            thread::sleep(Duration::from_millis(5));
        }
    }

    pub(super) fn archive_fixture() -> (tempfile::TempDir, PathBuf) {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("sample.zip");
        let mut zip = ZipWriter::new(fs::File::create(&source).unwrap());
        for (path, text) in [("alpha.txt", b"alpha".as_slice()), ("nested/beta.txt", b"beta".as_slice())] {
            zip.start_file(path, SimpleFileOptions::default().compression_method(CompressionMethod::Deflated)).unwrap();
            zip.write_all(text).unwrap();
        }
        zip.finish().unwrap();
        (fixture, source)
    }

    #[::core::prelude::v1::test]
    fn zip_issue_disclosure_retires_each_rejected_preview_and_its_scroll() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("collisions.zip");
        let destination = fixture.path().join("existing");
        fs::create_dir(&destination).unwrap();
        let mut zip = ZipWriter::new(fs::File::create(&source).unwrap());
        for index in 0..140 {
            let name = format!("entry-{index:03}.txt");
            zip.start_file(&name, SimpleFileOptions::default()).unwrap();
            fs::write(destination.join(name), b"existing").unwrap();
        }
        zip.finish().unwrap();
        let profile = AppDataRoot::from_settings_path(fixture.path().join("settings.json")).unwrap();
        let mut session = ArchiveExtractSession::new(profile);
        session.open(source).unwrap();
        session.set_destination(Some(destination)).unwrap();
        settle(&mut session);
        let catalog = session.snapshot();
        session.select_all(catalog.revision).unwrap();
        let revision = session.snapshot().revision;
        session.preview(revision).unwrap();
        settle(&mut session);
        let first = session.snapshot().plan_issues.expect("occupied outputs rejected");
        assert_eq!(first.issues().len(), 128);
        assert_eq!(first.omitted_issues(), 12);
        assert!(first.issues().iter().all(|issue| {
            issue.reason == multi_launcher::archive::PlanIssueReason::ExistingFileAtOutput
        }));
        session.preview(revision).unwrap();
        settle(&mut session);
        let second = session.snapshot().plan_issues.expect("repeated rejection");
        assert_eq!(first, second);
        assert!(!std::sync::Arc::ptr_eq(&first, &second));

        let app = gpui_test::TestAppContext::single();
        app.update(|cx| {
            let mut viewport = super::PreviewIssuesViewport::new(cx);
            viewport.sync(Some(&first), cx);
            viewport.expanded = true;
            viewport.scroll.set_offset(point(px(0.0), px(-42.0)));
            let generation = viewport.generation;
            viewport.sync(Some(&first), cx);
            assert!(viewport.expanded);
            assert_eq!(viewport.scroll.offset(), point(px(0.0), px(-42.0)));
            assert_eq!(viewport.generation, generation);
            viewport.sync(Some(&second), cx);
            assert!(!viewport.expanded);
            assert_eq!(viewport.scroll.offset(), point(px(0.0), px(0.0)));
            assert_ne!(viewport.generation, generation);
            viewport.sync(None, cx);
            assert!(viewport.matches(None));
        });
        session.close();
    }

    #[::core::prelude::v1::test]
    fn zip_jump_duplicate_names_keep_physical_identity_across_filter_and_sort() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("duplicates.zip");
        let mut zip = ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for path in ["b.txt", "a.txt", "c.txt"] {
            zip.start_file(path, SimpleFileOptions::default()).unwrap();
        }
        // ZipWriter rejects duplicates. Rename both equal-length local and central records.
        let mut bytes = zip.finish().unwrap().into_inner();
        for index in 0..=bytes.len() - 5 {
            if &bytes[index..index + 5] == b"c.txt" { bytes[index] = b'a'; }
        }
        fs::write(&source, bytes).unwrap();
        let profile = AppDataRoot::from_settings_path(fixture.path().join("settings.json")).unwrap();
        let mut session = ArchiveExtractSession::new(profile);
        session.open(source).unwrap();
        settle(&mut session);
        let catalog = session.snapshot().catalog.unwrap();
        let mut rows = super::CatalogRows::default();
        let names = |indexes: &[usize]| indexes.iter().map(|&i| super::jump::entry_name(catalog.entries()[i].id())).collect::<Vec<_>>();
        let original = names(&rows.update(&catalog, "", false));
        assert_ne!(original[1], original[2]);
        assert_eq!(names(&rows.update(&catalog, "A.", false)), original[1..]);
        assert_eq!(names(&rows.update(&catalog, "", true)), [original[1].clone(), original[2].clone(), original[0].clone()]);
        session.close();
    }

    #[test]
    fn zip_extract_facade_previews_selected_physical_entries_without_writing() {
        let (fixture, source) = archive_fixture();
        let original = fs::read(&source).unwrap();
        let destination = suggested_extract_destination(&source).unwrap();
        let profile = AppDataRoot::from_settings_path(fixture.path().join("settings.json")).unwrap();
        let mut session = ArchiveExtractSession::new(profile);
        let idle = session.snapshot();
        assert!(idle.catalog.is_none() && idle.preview.is_none());
        session.open(source.clone()).unwrap();
        session.set_destination(Some(destination.clone())).unwrap();
        settle(&mut session);
        let catalog = session.snapshot();
        let entries = catalog.catalog.as_ref().unwrap().entries();
        assert_eq!(entries.len(), 2);
        assert_eq!(catalog.selection.len(), 2);
        assert!(session.preview(idle.revision).is_err());
        session.set_selected(catalog.revision, SelectionTarget::Entry(entries[0].id()), false).unwrap();
        assert!(session.preview(catalog.revision).is_err());
        session.preview(session.snapshot().revision).unwrap();
        settle(&mut session);
        let ready = session.snapshot();
        let preview = ready.preview.expect("read-only plan");
        assert_eq!(preview.destination_path, destination);
        assert_eq!((preview.file_count, preview.directory_count), (1, 1));
        assert_eq!(preview.declared_output_bytes, 4);
        assert!(preview.outputs.iter().any(|output| output.path().as_str() == "nested/beta.txt"));
        assert!(preview.captured_policy.no_overwrite && preview.requires_destination_confirmation);
        assert!(!destination.exists());
        assert_eq!(fs::read(&source).unwrap(), original);
        session.clear_selection(ready.revision).unwrap();
        assert!(session.snapshot().preview.is_none());
        session.close();
    }

    #[test]
    fn zip_preview_output_rows_include_late_paths_and_directory_suffixes() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("many-outputs.zip");
        let witness = "zz-final-review-witness-with-a-long-name-for-horizontal-scrolling/zz-continued-output-path-with-another-component/zz-final-output-after-row-forty-eight.txt";
        let mut zip = ZipWriter::new(fs::File::create(&source).unwrap());
        zip.add_directory("nested/", SimpleFileOptions::default()).unwrap();
        for index in 0..30 {
            zip.start_file(format!("entry-{index:02}.txt"), SimpleFileOptions::default()).unwrap();
            zip.write_all(b"x").unwrap();
        }
        zip.start_file("nested/member.txt", SimpleFileOptions::default()).unwrap();
        zip.write_all(b"nested").unwrap();
        zip.start_file(witness, SimpleFileOptions::default()).unwrap();
        zip.write_all(b"last").unwrap();
        zip.finish().unwrap();

        let original = fs::read(&source).unwrap();
        let destination = fixture.path().join("extracted");
        let profile = AppDataRoot::from_settings_path(fixture.path().join("settings.json")).unwrap();
        let mut session = ArchiveExtractSession::new(profile);
        session.open(source.clone()).unwrap();
        session.set_destination(Some(destination.clone())).unwrap();
        settle(&mut session);
        let catalog = session.snapshot();
        session.select_all(catalog.revision).unwrap();
        let selected = session.snapshot();
        session.preview(selected.revision).unwrap();
        settle(&mut session);

        let ready = session.snapshot();
        let preview = ready.preview.as_ref().expect("read-only output plan");
        assert!(preview.outputs.len() > 24);
        let witness_index = preview.outputs.iter().position(|output| output.path().as_str() == witness).unwrap();
        assert!(witness_index > 24);
        assert_eq!(layout::planned_output_label(&preview.outputs[witness_index]), witness);
        let directory = preview.outputs.iter().find(|output| output.kind() == EntryKind::Directory).unwrap();
        assert!(layout::planned_output_label(directory).ends_with('/'));
        assert!(!destination.exists(), "previewing every output does not write the destination");
        assert_eq!(fs::read(&source).unwrap(), original, "the ZIP source remains unchanged");
        session.close();
    }

    #[test]
    fn zip_preview_output_viewport_retains_current_plan_and_resets_replaced_plans() {
        let (fixture, source) = archive_fixture();
        let profile = AppDataRoot::from_settings_path(fixture.path().join("settings.json")).unwrap();
        let mut session = ArchiveExtractSession::new(profile);
        session.open(source).unwrap();
        session.set_destination(Some(fixture.path().join("extracted"))).unwrap();
        settle(&mut session);
        let catalog = session.snapshot();
        session.select_all(catalog.revision).unwrap();
        let selected = session.snapshot();

        session.preview(selected.revision).unwrap();
        settle(&mut session);
        let first_preview = session.snapshot().preview.unwrap();
        let mut viewport = PreviewOutputViewport::default();
        viewport.sync(Some(&first_preview));
        viewport.rows.0.borrow().base_handle.set_offset(point(px(0.0), px(-35.0)));
        viewport.horizontal.set_offset(point(px(-52.0), px(0.0)));
        viewport.sync(Some(&first_preview));
        assert_eq!(viewport.rows.0.borrow().base_handle.offset(), point(px(0.0), px(-35.0)));
        assert_eq!(viewport.horizontal.offset(), point(px(-52.0), px(0.0)));

        session.preview(selected.revision).unwrap();
        settle(&mut session);
        let replacement = session.snapshot().preview.unwrap();
        assert_ne!(first_preview.id, replacement.id);
        viewport.sync(Some(&replacement));
        assert_eq!(viewport.rows.0.borrow().base_handle.offset(), point(px(0.0), px(0.0)));
        assert_eq!(viewport.horizontal.offset(), point(px(0.0), px(0.0)));

        viewport.sync(None);
        assert_eq!(viewport.preview_id, None);
        session.close();
    }

    #[test]
    fn zip_extract_confirmation_refuses_superseded_review_and_writes_exact_selection() {
        let (fixture, source) = archive_fixture();
        let original = fs::read(&source).unwrap();
        let destination = suggested_extract_destination(&source).unwrap();
        let profile = AppDataRoot::from_settings_path(fixture.path().join("settings.json")).unwrap();
        let mut session = ArchiveExtractSession::new(profile);
        session.open(source.clone()).unwrap();
        session.set_destination(Some(destination.clone())).unwrap();
        settle(&mut session);
        let catalog = session.snapshot();
        let alpha = catalog.catalog.as_ref().unwrap().entries()[0].id();
        session.set_selected(catalog.revision, SelectionTarget::Entry(alpha), false).unwrap();
        let revision = session.snapshot().revision;

        session.preview(revision).unwrap();
        settle(&mut session);
        let first_preview = session.snapshot().preview.unwrap().id;
        let first_review = session.acknowledge(first_preview).unwrap();
        assert!(!destination.exists(), "reviewing the preview does not write");

        session.preview(revision).unwrap();
        settle(&mut session);
        let current_preview = session.snapshot().preview.unwrap().id;
        assert_ne!(first_preview, current_preview, "even an unchanged draft gets a new plan");
        assert!(session.acknowledge(first_preview).is_err());
        assert!(session.confirm(first_review).is_err());
        assert!(!session.busy());
        assert!(!destination.exists(), "a stale confirmation does not start the writer");

        let current_review = session.acknowledge(current_preview).unwrap();
        assert!(!destination.exists());
        session.confirm(current_review).unwrap();
        settle(&mut session);
        let report = session.snapshot().report.unwrap();
        assert_eq!(report.status, "Extraction completed");
        assert_eq!(report.published_count, 1);
        assert_eq!(report.actual_bytes_written, 4);
        assert_eq!(report.unstarted_count, 0);
        assert!(report.created_destination_root && report.failure.is_none() && !report.cleanup_failed);
        assert_eq!(fs::read(destination.join("nested/beta.txt")).unwrap(), b"beta");
        assert!(!destination.join("alpha.txt").exists());
        assert_eq!(fs::read(&source).unwrap(), original);
        assert!(session.confirm(current_review).is_err(), "confirmation cannot be replayed");
    }

    #[test]
    fn downloads_zip_handoff_catalogs_only_the_exact_scanned_archive() {
        let (fixture, source) = archive_fixture();
        let profile_dir = tempfile::tempdir().unwrap();
        let profile = AppDataRoot::from_settings_path(profile_dir.path().join("settings.json")).unwrap();
        let destination = suggested_extract_destination(&source).unwrap();
        let preference_file = profile_dir.path().join("downloads_triage.json");
        let preferences = serde_json::to_vec(&serde_json::json!({
            "version": 1,
            "root": fixture.path().as_os_str().encode_wide().collect::<Vec<_>>(),
            "destination": destination.as_os_str().encode_wide().collect::<Vec<_>>(),
            "reviewed": [],
        })).unwrap();
        fs::write(&preference_file, &preferences).unwrap();
        let scan = scan_profile(&profile, &ScanCancellation::new(), SystemTime::now()).unwrap();
        assert_eq!(scan.suggested_destination(), Some(destination.as_path()));
        let entry = scan.rows().iter().find(|row| is_zip(row.entry())).unwrap().entry().clone();
        assert_eq!(entry.leaf().as_os_str(), "sample.zip");
        let original = fs::read(&source).unwrap();
        let mut session = ArchiveExtractSession::new(profile);
        session.open_exact(entry.clone()).unwrap();
        session.set_destination(scan.suggested_destination().map(std::path::Path::to_path_buf)).unwrap();
        settle(&mut session);
        let snapshot = session.snapshot();
        assert_eq!(snapshot.catalog.as_ref().unwrap().entries().len(), 2);
        assert!(snapshot.preview.is_none(), "handoff opens the catalog without preview or extraction");
        assert!(!destination.exists());
        assert_eq!(fs::read(&source).unwrap(), original);
        session.close();

        let mut replacement = ZipWriter::new(fs::File::create(&source).unwrap());
        replacement.start_file("different.txt", SimpleFileOptions::default()).unwrap();
        replacement.write_all(b"different valid ZIP at the same path").unwrap();
        replacement.finish().unwrap();
        session.open_exact(entry).unwrap();
        settle(&mut session);
        let stale = session.snapshot();
        assert!(stale.catalog.is_none(), "a stale row must not reopen the replacement by path");
        assert_eq!(stale.failure, Some("The selected file could not be admitted as a safe archive source."));
        assert!(!destination.exists());
        assert_eq!(fs::read(preference_file).unwrap(), preferences);
    }

    fn settle_create(session: &mut ArchiveCreateSession) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while session.busy() {
            assert!(Instant::now() < deadline, "ZIP creation worker did not retire");
            session.poll();
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn zip_create_requires_validated_revision_and_preserves_occupied_output() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("create-source.txt");
        let unused = fixture.path().join("unused.zip");
        let occupied = fixture.path().join("occupied.zip");
        let output = fixture.path().join("create-result.zip");
        fs::write(&source, b"created source").unwrap();
        fs::write(&occupied, b"existing output").unwrap();
        let mut session = ArchiveCreateSession::default();
        session.add_sources(session.snapshot().revision, vec![source.clone()]).unwrap();
        settle_create(&mut session);
        let snapshot = session.snapshot();
        assert_eq!(snapshot.members.len(), 1);
        let member = snapshot.members[0].id;
        session.set_output(snapshot.revision, unused.clone()).unwrap();
        assert!(session.start(session.snapshot().revision).is_err());
        session.validate(session.snapshot().revision).unwrap();
        settle_create(&mut session);
        let validated = session.snapshot().revision;
        session.edit(validated, member, "nested/renamed.txt".into()).unwrap();
        assert!(session.start(validated).is_err());
        assert!(session.start(session.snapshot().revision).is_err());
        session.validate(session.snapshot().revision).unwrap();
        settle_create(&mut session);
        assert!(!unused.exists(), "layout validation must not create a ZIP");

        let old_output = session.snapshot().revision;
        session.set_output(old_output, occupied.clone()).unwrap();
        assert!(session.start(old_output).is_err(), "the output receipt changed");
        session.start(session.snapshot().revision).unwrap();
        settle_create(&mut session);
        assert_eq!(session.snapshot().progress.phase, CreationPhase::Failed);
        assert_eq!(fs::read(&occupied).unwrap(), b"existing output");

        session.set_output(session.snapshot().revision, output.clone()).unwrap();
        session.start(session.snapshot().revision).unwrap();
        settle_create(&mut session);
        let result = session.snapshot();
        assert_eq!(result.progress.phase, CreationPhase::Finished);
        assert_eq!(result.run_output.as_deref(), Some(output.as_path()));
        assert_eq!(fs::read(&source).unwrap(), b"created source");
        let mut archive = ZipArchive::new(fs::File::open(output).unwrap()).unwrap();
        assert_eq!(archive.len(), 1);
        let mut entry = archive.by_name("nested/renamed.txt").unwrap();
        let mut archived = Vec::new();
        entry.read_to_end(&mut archived).unwrap();
        assert_eq!(archived, b"created source");
        assert!(!unused.exists());
    }
}
