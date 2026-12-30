//! Profile-scoped recent diagrams. File operations are serialized outside the UI thread.
use super::*;
use multi_launcher::diagram::{
    DiagramAuthoringKind, PendingDiagramTransition, RecentDiagramIndex, StagedSavedDiagramDuplicate,
    stage_saved_diagram_duplicate,
};
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::{Mutex, MutexGuard, OnceLock, Weak};
use std::task::{Context as TaskContext, Poll, Waker};

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

#[derive(Default)]
struct IndexState {
    requested: bool,
    loaded: bool,
    updating: bool,
    index: Option<RecentDiagramIndex>,
    load_error: Option<String>,
    write_error: Option<String>,
    generation: u64,
    commands: VecDeque<Option<PathBuf>>,
}

#[derive(Clone, Default)]
struct IndexSnapshot {
    loaded: bool,
    updating: bool,
    index: Option<RecentDiagramIndex>,
    load_error: Option<String>,
    write_error: Option<String>,
    generation: u64,
}

impl IndexSnapshot {
    fn contains_row(&self, generation: u64, query: &str, path: &Path) -> bool {
        !self.updating && self.generation == generation && self.index.as_ref().is_some_and(|index| {
            index.matching(query).any(|candidate| candidate == path)
        })
    }
}

pub(super) struct RecentService {
    path: PathBuf,
    state: Mutex<IndexState>,
    serial: Mutex<()>,
    subscribers: Mutex<Vec<Weak<RecentSignal>>>,
}

#[derive(Default)]
struct SignalState {
    version: u64,
    closed: bool,
    waker: Option<Waker>,
}

#[derive(Default)]
struct RecentSignal(Mutex<SignalState>);

struct RecentSubscription(Arc<RecentSignal>);

impl Drop for RecentSubscription {
    fn drop(&mut self) {
        let waker = {
            let mut state = lock(&self.0.0);
            state.closed = true;
            state.waker.take()
        };
        if let Some(waker) = waker { waker.wake(); }
    }
}

impl RecentSignal {
    fn changed(self: &Arc<Self>, seen: u64) -> RecentChanged {
        RecentChanged { signal: self.clone(), seen }
    }

    fn notify(&self) {
        let waker = {
            let mut state = lock(&self.0);
            if state.closed { return; }
            state.version = state.version.wrapping_add(1);
            state.waker.take()
        };
        if let Some(waker) = waker { waker.wake(); }
    }
}

struct RecentChanged {
    signal: Arc<RecentSignal>,
    seen: u64,
}

impl Future for RecentChanged {
    type Output = Option<u64>;

    fn poll(self: Pin<&mut Self>, cx: &mut TaskContext<'_>) -> Poll<Self::Output> {
        let mut state = lock(&self.signal.0);
        if state.closed { return Poll::Ready(None); }
        if state.version != self.seen { return Poll::Ready(Some(state.version)); }
        if state.waker.as_ref().is_none_or(|waker| !waker.will_wake(cx.waker())) {
            state.waker = Some(cx.waker().clone());
        }
        Poll::Pending
    }
}

impl RecentService {
    fn for_path(path: PathBuf) -> Arc<Self> {
        static SERVICES: OnceLock<Mutex<HashMap<PathBuf, Weak<RecentService>>>> = OnceLock::new();
        let mut services = lock(SERVICES.get_or_init(Mutex::default));
        services.retain(|_, service| service.strong_count() > 0);
        if let Some(service) = services.get(&path).and_then(Weak::upgrade) { return service; }
        let service = Arc::new(Self { path: path.clone(), state: Mutex::default(), serial: Mutex::default(), subscribers: Mutex::default() });
        services.insert(path, Arc::downgrade(&service));
        service
    }

    fn subscribe(&self) -> RecentSubscription {
        let signal = Arc::new(RecentSignal::default());
        let mut subscribers = lock(&self.subscribers);
        subscribers.retain(|subscriber| subscriber.strong_count() > 0);
        subscribers.push(Arc::downgrade(&signal));
        RecentSubscription(signal)
    }

    fn notify_subscribers(&self) {
        let signals = {
            let mut subscribers = lock(&self.subscribers);
            let signals: Vec<_> = subscribers.iter().filter_map(Weak::upgrade).collect();
            subscribers.retain(|subscriber| subscriber.strong_count() > 0);
            signals
        };
        for signal in signals { signal.notify(); }
    }

    fn request_load(&self) -> bool {
        let mut state = lock(&self.state);
        if state.requested { return false; }
        state.requested = true;
        state.updating = true;
        state.commands.push_back(None);
        true
    }

    fn snapshot(&self) -> IndexSnapshot {
        let state = lock(&self.state);
        IndexSnapshot { loaded: state.loaded, updating: state.updating, index: state.index.clone(), load_error: state.load_error.clone(),
            write_error: state.write_error.clone(), generation: state.generation }
    }

    fn queue_paths(&self, paths: Vec<PathBuf>) -> bool {
        if paths.is_empty() { return false; }
        {
            let mut state = lock(&self.state);
            state.requested = true;
            state.updating = true;
            state.commands.extend(paths.into_iter().map(Some));
        }
        true
    }

    /// Run on a background executor after queuing the accepted effects in order.
    pub(super) fn record_paths(&self, paths: Vec<PathBuf>) {
        if !self.queue_paths(paths) { return; }
        self.process();
    }

    pub(super) fn error(&self) -> Option<String> {
        let state = lock(&self.state);
        state.load_error.clone().or_else(|| state.write_error.clone())
    }

    fn process(&self) {
        let serial = lock(&self.serial);
        let mut worked = false;
        loop {
            let command = {
                let mut state = lock(&self.state);
                let Some(command) = state.commands.pop_front() else {
                    state.updating = false;
                    drop(state);
                    drop(serial);
                    if worked { self.notify_subscribers(); }
                    return;
                };
                command
            };
            worked = true;
            if !lock(&self.state).loaded {
                let result = RecentDiagramIndex::load(&self.path);
                let mut state = lock(&self.state);
                state.loaded = true;
                match result {
                    Ok(index) => { state.index = Some(index); state.generation = state.generation.wrapping_add(1); }
                    Err(error) => state.load_error = Some(error.to_string()),
                }
            }
            let Some(path) = command else { continue; };
            let Some(mut index) = lock(&self.state).index.clone() else { continue; };
            let result = index.record(path).and_then(|()| index.save(&self.path));
            let mut state = lock(&self.state);
            match result {
                Ok(()) => { state.index = Some(index); state.write_error = None; state.generation = state.generation.wrapping_add(1); }
                Err(error) => state.write_error = Some(error.to_string()),
            }
        }
    }
}

#[derive(Default)]
pub(super) struct RecentEffects {
    pub(super) saved: Option<PathBuf>,
    opened: Option<PathBuf>,
}

impl RecentEffects {
    pub(super) fn accepted_open(self, host_accepted: bool) -> Option<PathBuf> {
        self.opened.filter(|_| host_accepted)
    }
}

pub(super) fn accepted_effects(
    action: FileAction,
    pending: Option<&PendingDiagramTransition>,
    previous_path: Option<&Path>,
    was_dirty: bool,
    selected_save_path: Option<&Path>,
    document: &DiagramDocumentController,
    outcome: &Result<TransitionOutcome, DiagramDocumentError>,
) -> RecentEffects {
    let applied = matches!(outcome, Ok(TransitionOutcome::Applied));
    let mut effects = RecentEffects::default();
    match action {
        FileAction::Open if applied => effects.opened = document.path().map(Path::to_path_buf),
        FileAction::Save | FileAction::SaveAs if applied => effects.saved = document.path().map(Path::to_path_buf),
        FileAction::Resolve(TransitionDecision::Save) | FileAction::ResolveSaveAs => {
            let saved = if action == FileAction::ResolveSaveAs { selected_save_path } else { previous_path };
            // Saving can succeed before the pending Open fails to reread its target.
            if let Some(saved) = saved && (applied || was_dirty && !document.is_dirty() && document.path() == Some(saved)) {
                effects.saved = Some(saved.to_path_buf());
            }
        }
        _ => {}
    }
    if applied && matches!(action, FileAction::Resolve(_) | FileAction::ResolveSaveAs)
        && matches!(pending, Some(PendingDiagramTransition::Open(_) | PendingDiagramTransition::OpenReviewedCopy(_)))
    {
        effects.opened = document.path().map(Path::to_path_buf);
    }
    effects
}

pub(super) struct RecentDiagrams {
    service: Arc<RecentService>,
    expanded: bool,
    search: Entity<InputState>,
    _observe: Subscription,
    _subscription: RecentSubscription,
    duplicate: Option<Arc<AtomicBool>>,
}

impl RecentDiagrams {
    pub(super) fn new(path: PathBuf, window: &mut Window, cx: &mut Context<DiagramStudio>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx));
        let observe = cx.observe(&search, |_, _, cx| cx.notify());
        let service = RecentService::for_path(path);
        let subscription = service.subscribe();
        let signal = subscription.0.clone();
        cx.spawn(async move |view, cx| {
            let mut seen = 0;
            while let Some(version) = signal.changed(seen).await {
                seen = version;
                if view.update(cx, |_, cx| cx.notify()).is_err() { break; }
            }
        }).detach();
        Self { service, expanded: false, search, _observe: observe, _subscription: subscription, duplicate: None }
    }

    pub(super) fn duplicating(&self) -> bool { self.duplicate.is_some() }

    pub(super) fn retire_duplicate(&mut self) {
        if let Some(token) = self.duplicate.take() { token.store(true, Ordering::Release); }
    }

    fn owns_duplicate(&self, token: &Arc<AtomicBool>) -> bool {
        self.duplicate.as_ref().is_some_and(|active| Arc::ptr_eq(active, token))
    }

    fn complete_duplicate(&mut self, token: &Arc<AtomicBool>) -> bool {
        if !self.owns_duplicate(token) { return false; }
        self.duplicate = None;
        true
    }
}

fn duplicate_authorized(active: Option<&Arc<AtomicBool>>, token: &Arc<AtomicBool>, row_current: bool, host_current: bool) -> bool {
    active.is_some_and(|active| Arc::ptr_eq(active, token))
        && !token.load(Ordering::Acquire) && row_current && host_current
}

fn duplicate_picker_directory<'a>(active: Option<&'a Path>, index_path: &'a Path) -> Option<&'a Path> {
    active.and_then(Path::parent).filter(|directory| directory.is_dir())
        .or_else(|| index_path.parent().filter(|directory| directory.is_dir()))
}

fn duplicate_suggestion(source: &Path) -> String {
    let stem = source.file_stem().and_then(|stem| stem.to_str()).unwrap_or("diagram");
    format!("{stem}-copy.mld")
}

#[derive(Clone, PartialEq, Eq)]
struct DocumentBasis {
    identity: RenderDocumentIdentity,
    editor: Entity<TextareaState>,
    kind: DiagramAuthoringKind,
    revision: u64,
    source: Option<Rc<str>>,
    path: Option<PathBuf>,
}

#[derive(Clone)]
struct RecentRow {
    mount: utility_mount::MountReceipt,
    host: WindowId,
    native: Option<NativeWindow>,
    basis: DocumentBasis,
    search: Entity<InputState>,
    query: String,
    generation: u64,
    path: PathBuf,
}

impl DiagramStudio {
    pub(super) fn recent_service(&self) -> Arc<RecentService> { self.recents.service.clone() }

    pub(super) fn record_accepted_recent_open(&self, path: PathBuf, cx: &mut Context<Self>) {
        self.record_accepted_recent_path(path, "opened", cx);
    }

    fn record_accepted_recent_path(&self, path: PathBuf, action: &'static str, cx: &mut Context<Self>) {
        let service = self.recents.service.clone();
        if service.queue_paths(vec![path]) {
            let mount = self.mount.clone();
            let task = cx.background_executor().spawn(async move {
                service.process();
                service.error()
            });
            cx.spawn(async move |view, cx| {
                if let Some(error) = task.await {
                    let _ = view.update(cx, |studio, cx| {
                        if studio.open && studio.mount.matches(&mount) {
                            let notice = format!("The document was {action}, but recents could not be saved: {error}");
                            studio.message = Some(studio.message.take().map_or_else(|| notice.clone(), |message| format!("{message}\n{notice}")));
                            cx.notify();
                        }
                    });
                }
            }).detach();
        }
    }

    pub(super) fn recent_search_rehost_ready(&self, cx: &App) -> bool {
        !self.recents.search.read(cx).has_active_composition()
    }

    pub(super) fn rebind_recent_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.recent_search_rehost_ready(cx) { return; }
        let previous = self.recents.search.read(cx);
        let value = previous.value();
        let range = previous.selected_range();
        let reversed = previous.is_selection_reversed();
        let search = cx.new(|cx| InputState::new(window, cx).default_value(value));
        search.update(cx, |input, cx| input.set_selected_range_with_direction(range, reversed, cx));
        self.recents._observe = cx.observe(&search, |_, _, cx| cx.notify());
        self.recents.search = search;
    }

    fn recent_basis(&self, cx: &App) -> Option<DocumentBasis> {
        if !self.open || self.busy_without_recent_duplicate() || self.pending() || self.visual.template_interaction_blocked()
            || self.editor_camera.structural_capture_active() || !self.recent_search_rehost_ready(cx)
            || self.source.read(cx).has_active_composition() || !self.mermaid_graph_rehost_ready(cx)
            || !self.mermaid_colors_rehost_ready(cx) { return None; }
        let document = self.document.as_ref()?;
        let kind = document.authoring_kind()?;
        let (revision, source) = match kind {
            DiagramAuthoringKind::Mermaid => {
                let session = document.session()?;
                if session.draft() != self.source.read(cx).value().as_str() { return None; }
                (session.revision(), Some(Rc::from(session.draft())))
            }
            DiagramAuthoringKind::Visual => (document.visual_revision()?, None),
        };
        Some(DocumentBasis { identity: self.identity.clone(), editor: self.source.clone(), kind, revision, source,
            path: document.path().map(Path::to_path_buf) })
    }

    fn recent_row_current(&self, row: &RecentRow, window: &mut Window, cx: &App) -> bool {
        if !row.mount.is_current() || !self.mount.matches(&row.mount) || self.host.window_id() != row.host
            || window.window_handle().window_id() != row.host || self.native != row.native
            || self.recents.search != row.search || self.recents.search.read(cx).value().as_str() != row.query
            || !self.recents.expanded || self.recent_basis(cx).as_ref() != Some(&row.basis)
            || window.has_active_prompt() { return false; }
        self.recents.service.snapshot().contains_row(row.generation, &row.query, &row.path)
    }

    fn open_recent_diagram(&mut self, row: &RecentRow, window: &mut Window, cx: &mut Context<Self>) {
        if self.recents.duplicating() || !self.input_owner_current(window, cx) || !self.recent_row_current(row, window, cx) { return; }
        self.file_action_with_target(FileAction::Open, None, Some(row.path.clone()), window, cx);
    }

    fn duplicate_recent_diagram(&mut self, row: &RecentRow, window: &mut Window, cx: &mut Context<Self>) {
        if self.recents.duplicating() || !self.input_owner_current(window, cx) || !self.recent_row_current(row, window, cx) { return; }
        let (Some(native), Some(permit)) = (self.native, self.admission.admit()) else { return; };
        let mut picker = rfd::FileDialog::new().set_parent(&*window)
            .add_filter("Diagram Studio document", &[NATIVE_EXTENSION]).set_file_name(duplicate_suggestion(&row.path));
        if let Some(directory) = duplicate_picker_directory(row.basis.path.as_deref(), &self.recents.service.path) {
            picker = picker.set_directory(directory);
        }
        let source = row.path.clone();
        let native_path = row.basis.path.clone();
        let row = row.clone();
        let host = self.host;
        let token = Arc::new(AtomicBool::new(false));
        let worker_token = token.clone();
        let mount = row.mount.clone();
        let admission = self.admission.clone();
        self.recents.duplicate = Some(token.clone());
        let task = cx.background_executor().spawn(async move {
            let current = || mount.is_current() && native_window_is_valid(native)
                && !worker_token.load(Ordering::Acquire) && !admission.is_fenced();
            let result: Result<Option<StagedSavedDiagramDuplicate>, String> = (|| {
                if !current() || current_foreground_identity() != Some(native.identity) { return Ok(None); }
                let Some(path) = picker.save_file().filter(|_| current()) else { return Ok(None); };
                let path = multi_launcher::notes_markdown::publication::ensure_extension(path, NATIVE_EXTENSION);
                let staged = stage_saved_diagram_duplicate(&source, &path, native_path.as_deref())
                    .map_err(|error| error.to_string())?;
                Ok(Some(staged).filter(|_| current()))
            })();
            (result, permit)
        });
        cx.spawn(async move |view, cx| {
            let (staged, _permit) = task.await;
            let updated = host.update(cx, |_, window, app| {
                let _ = view.update(app, |studio, cx| {
                    let row_current = studio.recent_row_current(&row, window, cx);
                    let host_current = studio.input_owner_current(window, cx) && native_window_is_valid(native);
                    let authorized = duplicate_authorized(studio.recents.duplicate.as_ref(), &token, row_current, host_current);
                    if !studio.recents.complete_duplicate(&token) { return; }
                    if authorized {
                        match staged {
                            Ok(Some(staged)) => match staged.publish() {
                                Ok((path, _)) => {
                                    studio.message = Some(format!("Duplicated {} to {}. The active document was not changed.", row.path.display(), path.display()));
                                    studio.record_accepted_recent_path(path, "copied", cx);
                                }
                                Err(error) => studio.message = Some(format!("Could not duplicate {}: {error}", row.path.display())),
                            },
                            Err(error) => studio.message = Some(format!("Could not duplicate {}: {error}", row.path.display())),
                            Ok(None) => {}
                        }
                    } else if studio.open && studio.mount.matches(&row.mount) {
                        studio.message = Some("The recent diagram or its active owner changed; no copy was written.".into());
                    }
                    cx.notify();
                });
            });
            if updated.is_err() {
                let _ = view.update(cx, |studio, cx| {
                    if studio.recents.complete_duplicate(&token) { cx.notify(); }
                });
            }
        }).detach();
        cx.notify();
    }

    pub(super) fn recent_diagrams_toggle(&self, locked: bool, cx: &Context<Self>) -> impl IntoElement {
        let mount = self.mount.clone();
        let host = self.host.window_id();
        let native = self.native;
        self.jump.button(Button::new("diagram-recent-toggle").label(if self.recents.expanded { "Recent diagrams ▾" } else { "Recent diagrams ▸" })
            .disabled(locked).on_click(cx.listener(move |studio, _, window, cx| {
                if !mount.is_current() || !studio.mount.matches(&mount) || studio.host.window_id() != host
                    || window.window_handle().window_id() != host || studio.native != native
                    || !studio.input_owner_current(window, cx) || studio.busy() || studio.pending()
                    || !studio.recent_search_rehost_ready(cx) || window.has_active_prompt() { return; }
                studio.recents.expanded = !studio.recents.expanded;
                if studio.recents.expanded && studio.recents.service.request_load() {
                    let service = studio.recents.service.clone();
                    cx.background_executor().spawn(async move { service.process(); }).detach();
                }
                cx.notify();
            })), "recent", "Recent diagrams", 4, !locked, cx)
    }

    pub(super) fn recent_diagrams_panel(&self, locked: bool, cx: &Context<Self>) -> Option<impl IntoElement> {
        if !self.recents.expanded { return None; }
        let snapshot = self.recents.service.snapshot();
        let query = self.recents.search.read(cx).value().to_string();
        let basis = self.recent_basis(cx);
        let mut panel = div().flex().flex_col().gap_1().child(div().flex().items_center().gap_1()
            .child(Label::new("Find"))).child(Input::new(&self.recents.search).disabled(locked));
        if !snapshot.loaded { return Some(panel.child(Label::new("Loading recent diagrams…"))); }
        if let Some(error) = snapshot.load_error { return Some(panel.child(Label::new(format!("Recent list was preserved but could not be read: {error}")))); }
        if let Some(error) = snapshot.write_error {
            panel = panel.child(Label::new(format!("The document action succeeded, but recents could not be saved: {error}")));
        }
        let mut rows = div().id("diagram-recent-rows").flex().flex_col().gap_1().max_h(px(170.)).overflow_y_scroll();
        let mut count = 0;
        if let Some(index) = snapshot.index {
            for path in index.matching(&query) {
                count += 1;
                let row = basis.clone().map(|basis| RecentRow { mount: self.mount.clone(), host: self.host.window_id(),
                    native: self.native, basis, search: self.recents.search.clone(), query: query.clone(),
                    generation: snapshot.generation, path: path.clone() });
                let open_row = row.clone();
                rows = rows.child(div().id(gpui::ElementId::Path(std::sync::Arc::from(path.as_path()))).flex().items_center().gap_1()
                    .child(Button::new(SharedString::from(format!("diagram-recent-open:{}", path.display()))).label("Open").disabled(locked || snapshot.updating || row.is_none())
                        .on_click(cx.listener(move |studio, _, window, cx| {
                            if let Some(row) = &open_row { studio.open_recent_diagram(row, window, cx); }
                        })))
                    .child(Button::new(SharedString::from(format!("diagram-recent-duplicate:{}", path.display()))).label("Duplicate…").disabled(locked || snapshot.updating || row.is_none())
                        .on_click(cx.listener(move |studio, _, window, cx| {
                            if let Some(row) = &row { studio.duplicate_recent_diagram(row, window, cx); }
                        })))
                    .child(Label::new(path.display().to_string()).id("diagram-recent-path")));
            }
        }
        Some(if count == 0 { panel.child(Label::new("No recent diagrams match this search.")) } else { panel.child(rows) })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn accepted_paths(
        action: FileAction,
        pending: Option<&PendingDiagramTransition>,
        previous_path: Option<&Path>,
        was_dirty: bool,
        selected_save_path: Option<&Path>,
        document: &DiagramDocumentController,
        outcome: &Result<TransitionOutcome, DiagramDocumentError>,
    ) -> Vec<PathBuf> {
        let mut effects = accepted_effects(action, pending, previous_path, was_dirty, selected_save_path, document, outcome);
        effects.saved.take().into_iter().chain(effects.accepted_open(true)).collect()
    }

    fn saved_document(path: &Path, source: &str) -> DiagramDocumentController {
        let mut document = DiagramDocumentController::new();
        document.replace_source(source).unwrap();
        document.save_as(path).unwrap();
        document
    }

    #[::core::prelude::v1::test]
    fn duplicate_picker_uses_active_directory_or_profile_and_selected_name() {
        let directory = tempfile::tempdir().unwrap();
        let profile = directory.path().join("profile");
        let active_directory = directory.path().join("active");
        let selected_directory = directory.path().join("selected");
        std::fs::create_dir(&profile).unwrap();
        std::fs::create_dir(&active_directory).unwrap();
        std::fs::create_dir(&selected_directory).unwrap();
        let index = profile.join("diagram-recents.json");
        let active = active_directory.join("active.mld");
        let selected = selected_directory.join("café.version.mld");
        assert_eq!(duplicate_picker_directory(Some(&active), &index), Some(active_directory.as_path()));
        let missing = directory.path().join("missing").join("active.mld");
        assert_eq!(duplicate_picker_directory(Some(&missing), &index), Some(profile.as_path()));
        assert_eq!(duplicate_picker_directory(None, &index), Some(profile.as_path()));
        assert_eq!(duplicate_picker_directory(None, &missing), None);
        assert_eq!(duplicate_suggestion(&selected), "café.version-copy.mld");
        assert_eq!(duplicate_suggestion(Path::new("")), "diagram-copy.mld");
        let chosen = multi_launcher::notes_markdown::publication::ensure_extension(
            selected_directory.join("chosen.txt"), NATIVE_EXTENSION);
        assert_eq!(chosen, selected_directory.join("chosen.mld"));
    }

    #[::core::prelude::v1::test]
    fn dirty_open_records_only_accepted_save_and_open_in_order() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first.mld");
        let second = directory.path().join("second.mld");
        let mut document = saved_document(&first, "flowchart TD\nA --> B\n");
        saved_document(&second, "flowchart TD\nC --> D\n");
        document.replace_source("flowchart TD\nA --> E\n").unwrap();
        let previous = document.path().map(Path::to_path_buf);
        let dirty = document.is_dirty();
        let request = document.request_open(&second);
        assert!(matches!(request, Ok(TransitionOutcome::DecisionRequired)));
        assert!(accepted_paths(FileAction::Open, None, previous.as_deref(), dirty, None, &document, &request).is_empty());
        let pending = document.pending_transition().cloned();
        let outcome = document.resolve_pending(TransitionDecision::Save);
        let paths = accepted_paths(FileAction::Resolve(TransitionDecision::Save), pending.as_ref(),
            previous.as_deref(), dirty, None, &document, &outcome);
        assert_eq!(paths, [first.clone(), second.clone()]);
        let service = RecentService::for_path(directory.path().join("diagram-recents.json"));
        service.record_paths(paths);
        let snapshot = service.snapshot();
        assert_eq!(snapshot.index.as_ref().unwrap().paths(), [second.clone(), first.clone()]);
        assert!(snapshot.contains_row(snapshot.generation, "SECOND", &second));
        assert!(!snapshot.contains_row(snapshot.generation, "SECOND", &first));
        assert!(!snapshot.contains_row(snapshot.generation - 1, "", &second));
    }

    #[::core::prelude::v1::test]
    fn save_as_and_failed_pending_open_record_only_the_successful_save() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("target.mld");
        let saved = directory.path().join("saved.mld");
        saved_document(&target, "flowchart TD\nC --> D\n");
        let mut document = DiagramDocumentController::new();
        document.replace_source("flowchart TD\nA --> B\n").unwrap();
        assert!(matches!(document.request_open(&target), Ok(TransitionOutcome::DecisionRequired)));
        let pending = document.pending_transition().cloned();
        std::fs::remove_file(&target).unwrap();
        let outcome = document.resolve_pending_save_as(&saved);
        assert!(outcome.is_err());
        assert_eq!(accepted_paths(FileAction::ResolveSaveAs, pending.as_ref(), None, true, Some(&saved), &document, &outcome), [saved]);
    }

    #[::core::prelude::v1::test]
    fn cancel_discard_and_save_then_close_record_only_accepted_effects() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first.mld");
        let second = directory.path().join("second.mld");
        let mut document = saved_document(&first, "flowchart TD\nA --> B\n");
        saved_document(&second, "flowchart TD\nC --> D\n");
        document.replace_source("flowchart TD\nA --> E\n").unwrap();
        document.request_open(&second).unwrap();
        let pending = document.pending_transition().cloned();
        let cancelled = document.resolve_pending(TransitionDecision::Cancel);
        assert!(accepted_paths(FileAction::Resolve(TransitionDecision::Cancel), pending.as_ref(), Some(&first), true,
            None, &document, &cancelled).is_empty());
        document.request_open(&second).unwrap();
        let pending = document.pending_transition().cloned();
        let discarded = document.resolve_pending(TransitionDecision::Discard);
        assert_eq!(accepted_paths(FileAction::Resolve(TransitionDecision::Discard), pending.as_ref(), Some(&first), true,
            None, &document, &discarded), [second.clone()]);
        document.replace_source("flowchart TD\nC --> F\n").unwrap();
        document.request_close().unwrap();
        let pending = document.pending_transition().cloned();
        let closed = document.resolve_pending(TransitionDecision::Save);
        assert_eq!(accepted_paths(FileAction::Resolve(TransitionDecision::Save), pending.as_ref(), Some(&second), true,
            None, &document, &closed), [second]);
    }

    #[::core::prelude::v1::test]
    fn corrupt_and_externally_changed_indexes_are_preserved() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("diagram-recents.json");
        let first = directory.path().join("first.mld");
        let second = directory.path().join("second.mld");
        std::fs::write(&path, b"corrupt index").unwrap();
        let service = RecentService::for_path(path.clone());
        assert!(service.request_load());
        service.process();
        assert!(service.snapshot().load_error.is_some());
        service.record_paths(vec![first.clone()]);
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), b"corrupt index");

        let other_path = directory.path().join("other-recents.json");
        let service = RecentService::for_path(other_path.clone());
        service.record_paths(vec![first.clone()]);
        let external = b"externally changed";
        std::fs::write(&other_path, external).unwrap();
        service.record_paths(vec![second]);
        let snapshot = service.snapshot();
        assert!(snapshot.write_error.is_some());
        assert_eq!(snapshot.index.unwrap().paths(), [first]);
        assert_eq!(std::fs::read(other_path).unwrap().as_slice(), external);
    }

    #[::core::prelude::v1::test]
    fn retired_host_does_not_record_open_but_keeps_completed_save() {
        let directory = tempfile::tempdir().unwrap();
        let first = directory.path().join("first.mld");
        let second = directory.path().join("second.mld");
        let mut document = saved_document(&first, "flowchart TD\nA --> B\n");
        saved_document(&second, "flowchart TD\nC --> D\n");
        document.replace_source("flowchart TD\nA --> E\n").unwrap();
        assert!(matches!(document.request_open(&second), Ok(TransitionOutcome::DecisionRequired)));
        let pending = document.pending_transition().cloned();
        let outcome = document.resolve_pending(TransitionDecision::Save);
        let mut effects = accepted_effects(FileAction::Resolve(TransitionDecision::Save), pending.as_ref(),
            Some(&first), true, None, &document, &outcome);
        let service = RecentService::for_path(directory.path().join("diagram-recents.json"));
        service.record_paths(effects.saved.take().into_iter().collect());
        assert!(effects.accepted_open(false).is_none());
        assert_eq!(service.snapshot().index.unwrap().paths(), [first]);
    }

    #[::core::prelude::v1::test]
    fn duplicate_rejects_retired_owner_and_stale_row_before_publication() {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("saved.mld");
        let destination = directory.path().join("copy.mld");
        let mut document = saved_document(&source, "flowchart TD\nA --> B\n");
        document.replace_source("flowchart LR\nC --> D\n").unwrap();
        let revision = document.session().unwrap().revision();
        let draft = document.session().unwrap().draft().to_owned();
        let service = RecentService::for_path(directory.path().join("diagram-recents.json"));
        service.record_paths(vec![source.clone()]);
        let snapshot = service.snapshot();
        let token = Arc::new(AtomicBool::new(false));
        let other = Arc::new(AtomicBool::new(false));
        let staged = stage_saved_diagram_duplicate(&source, &destination, document.path()).unwrap();
        assert!(duplicate_authorized(Some(&token), &token, snapshot.contains_row(snapshot.generation, "", &source), true));
        assert!(!duplicate_authorized(Some(&other), &token, true, true));
        assert!(!duplicate_authorized(Some(&token), &token, true, false));
        service.record_paths(vec![directory.path().join("other.mld")]);
        let row_current = service.snapshot().contains_row(snapshot.generation, "", &source);
        assert!(!duplicate_authorized(Some(&token), &token, row_current, true));
        token.store(true, Ordering::Release);
        assert!(!duplicate_authorized(Some(&token), &token, true, true));
        drop(staged);
        assert!(!destination.exists());
        assert_eq!(document.path(), Some(source.as_path()));
        assert_eq!(document.session().unwrap().revision(), revision);
        assert_eq!(document.session().unwrap().draft(), draft);
        assert!(document.is_dirty());
    }

    #[derive(Default)]
    struct WakeCount(std::sync::atomic::AtomicUsize);

    impl std::task::Wake for WakeCount {
        fn wake(self: Arc<Self>) { self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst); }
    }

    #[::core::prelude::v1::test]
    fn load_and_write_wake_each_retained_view_and_retirement_closes_its_wait() {
        use std::sync::atomic::Ordering;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("diagram-recents.json");
        let service = RecentService::for_path(path.clone());
        let other_view_service = RecentService::for_path(path);
        assert!(Arc::ptr_eq(&service, &other_view_service));
        let first = service.subscribe();
        let second = other_view_service.subscribe();
        let first_signal = first.0.clone();
        let second_signal = second.0.clone();
        let first_wakes = Arc::new(WakeCount::default());
        let second_wakes = Arc::new(WakeCount::default());
        let first_waker = Waker::from(first_wakes.clone());
        let second_waker = Waker::from(second_wakes.clone());
        let mut first_wait = Box::pin(first_signal.changed(0));
        let mut second_wait = Box::pin(second_signal.changed(0));
        assert!(first_wait.as_mut().poll(&mut TaskContext::from_waker(&first_waker)).is_pending());
        assert!(second_wait.as_mut().poll(&mut TaskContext::from_waker(&second_waker)).is_pending());
        assert!(service.request_load());
        service.process();
        assert_eq!(first_wakes.0.load(Ordering::SeqCst), 1);
        assert_eq!(second_wakes.0.load(Ordering::SeqCst), 1);
        assert_eq!(first_wait.as_mut().poll(&mut TaskContext::from_waker(&first_waker)), Poll::Ready(Some(1)));
        assert_eq!(second_wait.as_mut().poll(&mut TaskContext::from_waker(&second_waker)), Poll::Ready(Some(1)));

        let mut first_wait = Box::pin(first_signal.changed(1));
        let mut second_wait = Box::pin(second_signal.changed(1));
        assert!(first_wait.as_mut().poll(&mut TaskContext::from_waker(&first_waker)).is_pending());
        assert!(second_wait.as_mut().poll(&mut TaskContext::from_waker(&second_waker)).is_pending());
        drop(first);
        assert_eq!(first_wakes.0.load(Ordering::SeqCst), 2);
        assert_eq!(first_wait.as_mut().poll(&mut TaskContext::from_waker(&first_waker)), Poll::Ready(None));
        service.record_paths(vec![directory.path().join("document.mld")]);
        assert_eq!(second_wakes.0.load(Ordering::SeqCst), 2);
        assert_eq!(second_wait.as_mut().poll(&mut TaskContext::from_waker(&second_waker)), Poll::Ready(Some(2)));
        assert!(other_view_service.snapshot().loaded);
        assert!(!other_view_service.snapshot().updating);
    }
}
