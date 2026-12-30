//! Saved Search rows use the Manager's store and explicit playback owner.
use super::*;
use multi_launcher::commands::{Command, MacroCommand, parse_action};
use multi_launcher::mkmacro::runtime::{ExplicitRunKind, PreparedExplicitRun};
use multi_launcher::plugins::mkmacro::{MkMacroPluginSettings, project_macro_search};
use std::sync::{OnceLock, mpsc::Sender};

#[derive(Default)]
struct Publication {
    changed: AtomicBool,
    wake: OnceLock<Sender<()>>,
}

/// The first Manager or Search worker opens the watcher. Neither waits for
/// disk or another opener on the GPUI thread. A failed open remains retryable.
#[derive(Clone, Default)]
pub(in crate::gpui_frontend) struct StoreSource {
    store: Arc<once_cell::sync::OnceCell<Arc<MkMacroStore>>>,
    publication: Arc<Publication>,
    preparations: Arc<std::sync::atomic::AtomicU64>,
    membership_epoch: Arc<std::sync::atomic::AtomicU64>,
}

struct Preparation(Arc<std::sync::atomic::AtomicU64>);
impl Drop for Preparation {
    fn drop(&mut self) { self.0.fetch_sub(1, Ordering::AcqRel); }
}

impl StoreSource {
    fn prepare_membership_work(&self) -> (Preparation, u64) {
        self.preparations.fetch_add(1, Ordering::AcqRel);
        (Preparation(self.preparations.clone()), self.membership_epoch.load(Ordering::Acquire))
    }

    pub(super) fn membership_busy(&self) -> bool { self.preparations.load(Ordering::Acquire) != 0 }
    pub(super) fn retire_membership(&self) { self.retire_search_preparations(); }
    fn retire_search_preparations(&self) { self.membership_epoch.fetch_add(1, Ordering::AcqRel); }
    fn membership_current(&self, epoch: u64) -> bool { self.membership_epoch.load(Ordering::Acquire) == epoch }

    pub(in crate::gpui_frontend) fn prepare_radial(
        &self, document: &multi_launcher::radial::dynamic::MacroDocumentSnapshot, id: u64,
    ) -> anyhow::Result<PreparedExplicitRun> {
        let store = self.store.get().ok_or_else(|| anyhow::anyhow!("The macro store is unavailable."))?;
        anyhow::ensure!(document.matches(&store.snapshot()), "The saved macro document changed.");
        let baseline = store.authoring_baseline()?;
        anyhow::ensure!(baseline.document() == &store.snapshot() && document.matches(&store.snapshot()),
            "The saved macro document changed.");
        let prepared = PreparedExplicitRun::compile(&baseline, id)?;
        anyhow::ensure!(store.authoring_baseline_is_current(&baseline)? && document.matches(&store.snapshot()),
            "The saved macro document changed before Run.");
        Ok(prepared)
    }

    pub(in crate::gpui_frontend) fn snapshot(&self) -> Option<Arc<MkMacroDocument>> {
        self.store.get().map(|store| store.snapshot())
    }

    pub(super) fn bind(&self, wake: Sender<()>) {
        let _ = self.publication.wake.set(wake);
    }

    #[cfg(windows)]
    pub(in crate::gpui_frontend) fn take_publication(&self) -> bool {
        self.publication.changed.swap(false, Ordering::AcqRel)
    }

    pub(in crate::gpui_frontend) fn open(&self, directory: PathBuf) -> anyhow::Result<Arc<MkMacroStore>> {
        self.store.get_or_try_init(|| {
            let store = Arc::new(MkMacroStore::open(directory)?.0);
            let publication = self.publication.clone();
            // Installing the observer fences the initial snapshot too. The
            // worker will already read it, so only later publications wake us.
            let installed = AtomicBool::new(false);
            store.set_publication_observer(Arc::new(
                multi_launcher::mkmacro::store::DocumentPublicationObserver {
                    before: Arc::new(|| {
                        multi_launcher::paste_sequence::admission::physical_paste_bridge()
                            .begin_source_publication();
                    }),
                    after: Arc::new(move || {
                        multi_launcher::paste_sequence::admission::physical_paste_bridge()
                            .finish_source_publication();
                        if installed.swap(true, Ordering::AcqRel)
                            && !publication.changed.swap(true, Ordering::AcqRel)
                            && let Some(wake) = publication.wake.get()
                        {
                            let _ = wake.send(());
                        }
                    }),
                },
            ));
            Ok::<_, anyhow::Error>(store)
        }).cloned()
    }
}

fn radial_macro_source_current(
    enabled: bool, document: &multi_launcher::radial::dynamic::MacroDocumentSnapshot,
    snapshot: Option<Arc<MkMacroDocument>>,
) -> bool {
    enabled && snapshot.is_some_and(|snapshot| document.matches(&snapshot))
}

pub(in crate::gpui_frontend) fn is_named_query(query: &str) -> bool {
    let (base, _) = multi_launcher::common::query::split_action_filters(query);
    multi_launcher::common::strip_prefix_ci(base.trim(), "mkmacro ").is_some()
}

fn search_preference_affects(query: &str) -> bool {
    let (base, _) = multi_launcher::common::query::split_action_filters(query);
    base.trim().eq_ignore_ascii_case(KEY)
        || multi_launcher::common::strip_prefix_ci(base.trim(), "mkmacro ").is_some()
}

struct Projection {
    query: String,
    effective: String,
    rows: Vec<Action>,
    store: Arc<MkMacroStore>,
    snapshot: Arc<MkMacroDocument>,
    baseline: MkMacroAuthoringBaseline,
}

impl Projection {
    fn load(query: String, store: Arc<MkMacroStore>) -> anyhow::Result<Self> {
        let snapshot = store.snapshot();
        let baseline = store.authoring_baseline()?;
        anyhow::ensure!(baseline.document() == &snapshot,
            "The saved macro document changed. Try the search again.");
        let (effective, _) = multi_launcher::common::query::split_action_filters(&query);
        let rows = project_macro_search(&snapshot, &effective);
        Ok(Self { query, effective, rows, store, snapshot, baseline })
    }

    fn current(&self, query: &str) -> bool {
        self.query == query && Arc::ptr_eq(&self.snapshot, &self.store.snapshot())
    }

    fn command(&self, query: &str, row: &Action) -> Option<MacroCommand> {
        if !self.current(query) || !self.rows.contains(row) { return None; }
        match parse_action(row).ok()? {
            Command::Macro(command @ (MacroCommand::MkDialog | MacroCommand::MkRun(_))) => Some(command),
            _ => None,
        }
    }

    fn prepare(&self, row: &Action) -> anyhow::Result<PreparedExplicitRun> {
        let Some(MacroCommand::MkRun(id)) = self.command(&self.query, row) else {
            anyhow::bail!("The selected saved macro changed.");
        };
        let prepared = PreparedExplicitRun::compile(&self.baseline, id)?;
        anyhow::ensure!(matches!(prepared.kind(), ExplicitRunKind::NoInput | ExplicitRunKind::Keyboard),
            "Search runs support Delay, Set Variable and checked keyboard input. Open the macro editor for other actions.");
        anyhow::ensure!(self.store.authoring_baseline_is_current(&self.baseline)?
            && self.current(&self.query), "The saved macro document changed before Run.");
        Ok(prepared)
    }
}

#[derive(Default)]
pub(in crate::gpui_frontend) struct Provider {
    settings: MkMacroPluginSettings,
    projection: Option<Arc<Projection>>,
}

impl Provider {
    pub(in crate::gpui_frontend) fn retire_projection(&mut self) {
        self.projection = None;
    }

    pub(in crate::gpui_frontend) fn configure(&mut self, value: Option<&serde_json::Value>) {
        self.settings = value.cloned().and_then(|value| serde_json::from_value(value).ok())
            .unwrap_or_default();
    }

    fn adopt_search_preference(&mut self, enabled: bool, source: &StoreSource) -> bool {
        if self.settings.enabled == enabled { return false; }
        // A disable/enable cycle must also invalidate work that has not yet
        // published a projection. Running macros and hotkeys have separate owners.
        source.retire_search_preparations();
        self.retire_projection();
        self.settings.enabled = enabled;
        true
    }
}

impl multi_launcher::plugin::Plugin for Provider {
    fn name(&self) -> &str { KEY }
    fn description(&self) -> &str { "Mouse and keyboard automation macros" }
    fn capabilities(&self) -> &[&str] { &["search"] }
    fn query_prefixes(&self) -> &[&str] { &[KEY] }
    fn search(&self, query: &str) -> Vec<Action> {
        if !self.settings.enabled { return Vec::new(); }
        if let Some(row) = opener(query) { return vec![row]; }
        self.projection.as_ref().filter(|p| p.effective == query && p.current(&p.query))
            .map(|p| p.rows.clone()).unwrap_or_default()
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn context_mkmacro_publication(
        &self, source: &ContextFavoriteReceipt, id: u64, cx: &App,
    ) -> Option<Arc<MkMacroDocument>> {
        let action = &source.result.action;
        if id == 0 || !self.mkmacro_search_enabled() || !self.context_editor_transfer_current(source, cx)
            || !matches!(parse_action(action).ok(), Some(Command::Macro(MacroCommand::MkRun(found))) if found == id)
        { return None; }
        let projection = self.search_catalog.providers.mkmacro.projection.as_ref()?;
        if !projection.owns_row(&self.launcher_results, source.generation, source.row, action)
            || projection.query != source.invocation.history_query
            || projection.snapshot.macros.iter().filter(|item| item.id == id).count() != 1
        { return None; }
        Some(projection.snapshot.clone())
    }

    pub(in crate::gpui_frontend) fn apply_mkmacro_search_preference(
        &mut self, enabled: bool, cx: &mut Context<Self>,
    ) {
        if !self.search_catalog.providers.mkmacro.adopt_search_preference(
            enabled, &self.mkmacro_playback.lifetime.source,
        ) { return; }
        self.radial_runtime.invalidate_query_configuration();
        let query = self.query.read(cx).value().to_string();
        if search_preference_affects(&query) {
            self.refresh_launcher_results_with_viewport(query, false, cx);
        }
        cx.notify();
    }

    pub(in crate::gpui_frontend) fn start_radial_saved_macro(
        &mut self, document: multi_launcher::radial::dynamic::MacroDocumentSnapshot, id: u64,
        keyboard_target: Option<multi_launcher::active_window::ExternalKeyboardTarget>,
        current: Arc<dyn Fn() -> bool + Send + Sync>, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !radial_macro_source_current(self.mkmacro_search_enabled(), &document,
            self.mkmacro_playback.lifetime.source.snapshot()) { return; }
        let (Some(native), Some(focus)) = (self.native_window, window.focused(cx)) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !current() || !self.named_mkmacro_host_current(native, revision, &focus, window, cx) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let lifetime = self.mkmacro_playback.lifetime.clone();
        let source = lifetime.source.clone();
        let (preparation, membership_epoch) = source.prepare_membership_work();
        let blurred = Rc::new(Cell::new(false));
        let lost = blurred.clone();
        let blur = cx.on_blur(&focus, window, move |_, _, _| lost.set(true));
        cx.spawn_in(window, async move |root, cx| {
            let worker_document = document.clone();
            let prepared = cx.background_executor().spawn(async move {
                let prepared = lifetime.source.prepare_radial(&worker_document, id)?;
                let store = lifetime.source.store.get().ok_or_else(|| anyhow::anyhow!("The macro store is unavailable."))?.clone();
                let pair = playback::runtime_for_store(&lifetime, store.clone());
                anyhow::ensure!(Arc::ptr_eq(pair.store(), &store), "The saved macro store changed.");
                Ok::<_, anyhow::Error>(prepared)
            }).await;
            let _ = root.update_in(cx, |root, window, cx| {
                if blurred.get() || !source.membership_current(membership_epoch) || !current() || !radial_macro_source_current(root.mkmacro_search_enabled(), &document,
                    root.mkmacro_playback.lifetime.source.snapshot())
                    || !root.named_mkmacro_host_current(native, revision, &focus, window, cx) { return; }
                let result = prepared.and_then(|prepared| {
                    anyhow::ensure!(root.mkmacro_playback.active_id().is_none(), "A macro is already running.");
                    if let Some(view) = root.mkmacro.as_ref().map(|manager| manager.read(cx)) && view.open {
                        anyhow::ensure!(!view.busy() && !view.close_prompt && view.authoring_confirmation.is_none()
                            && view.folder_operation.is_none(), "Finish the current macro operation before Run.");
                        if let Some(reason) = view.recording_review_block_reason() { anyhow::bail!(reason); }
                    }
                    if let Some(reason) = playback::shutdown_block_reason(&root.mkmacro_playback.lifetime)
                        .map_err(anyhow::Error::msg)? { anyhow::bail!(reason); }
                    anyhow::ensure!(matches!(prepared.kind(), ExplicitRunKind::NoInput | ExplicitRunKind::Keyboard),
                        "This macro requires the macro editor's input surface.");
                    let keyboard = if prepared.kind() == ExplicitRunKind::Keyboard {
                        let mount = root.mkmacro_playback.search_mount.attach();
                        let receipt = playback::KeyboardRun::capture_radial(root, &mount, Some(native), &focus, window, keyboard_target)?;
                        anyhow::ensure!(receipt.hand_back(), "The original macro keyboard target changed.");
                        Some(receipt)
                    } else { None };
                    root.mkmacro_playback.start(prepared, keyboard)
                });
                match result {
                    Ok(id) => {
                        root.poll_mkmacro_run(id, cx);
                        if let Some(manager) = &root.mkmacro { manager.update(cx, |_, cx| cx.notify()); }
                    }
                    Err(error) => root.launcher_search_error = Some(error.to_string()),
                }
                cx.notify();
            });
            drop(blur);
            drop(permit);
            drop(preparation);
        }).detach();
    }

    pub(in crate::gpui_frontend) fn mkmacro_search_enabled(&self) -> bool {
        self.search_catalog.providers.mkmacro.settings.enabled
            && !self.plugin_membership_uncertain
            && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == KEY)
            && self.enabled_plugins.as_ref().is_none_or(|enabled| enabled.contains(KEY))
            && multi_launcher::settings::provider_search_capability_enabled(
                self.enabled_capabilities.as_ref(), KEY)
    }

    pub(in crate::gpui_frontend) fn mkmacro_row_is_current(&self, query: &str, row: &Action) -> bool {
        self.mkmacro_search_enabled() && (current_provider(query, row,
            self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
            || self.search_catalog.providers.mkmacro.projection.as_ref()
                .is_some_and(|projection| projection.command(query, row).is_some()))
    }

    pub(in crate::gpui_frontend) fn prepare_named_mkmacro_search(
        &mut self, query: &str, scroll: bool, cx: &mut Context<Self>,
    ) -> bool {
        if !is_named_query(query) || !self.mkmacro_search_enabled() {
            self.search_catalog.providers.mkmacro.projection = None;
            return false;
        }
        if self.search_catalog.providers.mkmacro.projection.as_ref().is_some_and(|p| p.current(query)) {
            return false;
        }
        self.search_catalog.providers.mkmacro.projection = None;
        let layout = self.search_catalog.resolve_result_layout(query, self.enabled_plugins.as_ref());
        self.launcher_results.replace(query.to_owned(), Vec::new(), layout, self.search_catalog.page_jump);
        self.reconcile_note_remove_results(query);
        self.fresh_search_enter = None;
        self.launcher_results_scroll = Default::default();
        if scroll { self.root_scroll.scroll_to_top_of_item(ROOT_SCROLL_SEARCH_ITEM); }
        let Some(permit) = self.restart_admission.admit() else { return true; };
        let generation = self.launcher_results.generation;
        let signal = self.launcher_results.generation_signal.clone();
        let query = query.to_owned();
        let directory = self.app_data_root.path().to_path_buf();
        let source = self.mkmacro_playback.lifetime.source.clone();
        let (preparation, membership_epoch) = source.prepare_membership_work();
        let current_source = source.clone();
        cx.spawn(async move |root, cx| {
            let raw = query.clone();
            let loaded = cx.background_executor().spawn(async move {
                if signal.load(Ordering::Acquire) != generation { return None; }
                Some(source.open(directory).and_then(|store| Projection::load(raw, store)))
            }).await;
            let accepted = root.update(cx, |root, cx| {
                if root.launcher_results.generation != generation || root.launcher_results.query != query
                    || !current_source.membership_current(membership_epoch)
                    || root.query.read(cx).value().as_str() != query || !root.mkmacro_search_enabled()
                    || root.restart_admission.is_fenced() { return None; }
                let request = match loaded {
                    Some(Ok(projection)) => {
                        root.search_catalog.providers.mkmacro.projection = Some(Arc::new(projection));
                        root.refresh_quick_tool_projection(dashboard::ProjectionOwner::NamedMacro, &query, generation, scroll, cx)
                    }
                    Some(Err(error)) => { root.launcher_search_error = Some(error.to_string()); None }
                    None => return None,
                };
                cx.notify();
                request
            });
            if let Ok(Some(request)) = accepted && let Some(root) = root.upgrade() {
                let host = cx.update(|app| root.read(app).root_window);
                if let Some(host) = host {
                    let _ = super::super::update_kit_window_content(host, &root, cx, |root, window, cx| {
                        root.deliver_quick_tool_projection(request, window, cx);
                    });
                }
            }
            drop(permit);
            drop(preparation);
        }).detach();
        true
    }

    #[cfg(windows)]
    pub(in crate::gpui_frontend) fn refresh_named_mkmacro_publication(&mut self, cx: &mut Context<Self>) {
        let query = self.query.read(cx).value().to_string();
        if self.launcher_results.query == query && is_named_query(&query)
            && self.mkmacro_search_enabled() && !self.restart_admission.is_fenced()
            && !self.search_catalog.providers.mkmacro.projection.as_ref().is_some_and(|p| p.current(&query))
        {
            self.refresh_launcher_results_with_viewport(query, false, cx);
            cx.notify();
        }
    }

    pub(in crate::gpui_frontend) fn named_mkmacro_host_current(
        &self, native: NativeWindow, revision: u64, focus: &FocusHandle,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        #[cfg(windows)]
        if !self.root_visibility.is_current_visible_revision(revision, native)
            || self.root_visibility.has_current_visibility_request()
        {
            return false;
        }
        self.native_window == Some(native) && self.root_window == Some(window.window_handle())
            && checked_native_window(window) == Ok(Some(native)) && native_window_is_valid(native)
            && current_foreground_identity() == Some(native.identity)
            && self.root_visibility.is_current(revision, true)
            && !self.restart_admission.is_fenced() && !self.dashboard_body_owned(cx)
            && window.is_window_active() && !window.has_active_prompt() && !window.has_active_dialog(cx)
            && self.external_owner_is_current(Some(focus), window, cx)
    }

    pub(in crate::gpui_frontend) fn activate_mkmacro_result(
        &mut self, query: String, row: Action, generation: u64, index: usize, epoch: u64,
        source: ActivationSource, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.mkmacro_row_is_current(&query, &row) { return; }
        if current_provider(&query, &row, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref()) {
            self.open_mkmacro(window, cx);
            return;
        }
        if !matches!(source, ActivationSource::Click | ActivationSource::Enter) { return; }
        let Some(projection) = self.search_catalog.providers.mkmacro.projection.clone() else { return; };
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        if !self.named_mkmacro_host_current(native, revision, &focus, window, cx) { return; }
        match projection.command(&query, &row) {
            Some(MacroCommand::MkDialog) => {
                self.open_mkmacro(window, cx);
                return;
            }
            Some(MacroCommand::MkRun(_)) => {}
            _ => return,
        }
        if self.mkmacro_playback.active_id().is_some() {
            self.launcher_search_error = Some("A macro is already running.".into());
            cx.notify();
            return;
        }
        let Some(permit) = self.restart_admission.admit() else { return; };
        self.launcher_search_error = None;
        let lifetime = self.mkmacro_playback.lifetime.clone();
        let source = lifetime.source.clone();
        let (preparation, membership_epoch) = source.prepare_membership_work();
        let blurred = Rc::new(Cell::new(false));
        let lost = blurred.clone();
        let blur = cx.on_blur(&focus, window, move |_, _, _| lost.set(true));
        cx.spawn_in(window, async move |root, cx| {
            let worker = projection.clone();
            let action = row.clone();
            let prepared = cx.background_executor().spawn(async move {
                let prepared = worker.prepare(&action)?;
                let pair = playback::runtime_for_store(&lifetime, worker.store.clone());
                anyhow::ensure!(Arc::ptr_eq(pair.store(), &worker.store), "The saved macro store changed.");
                Ok::<_, anyhow::Error>(prepared)
            }).await;
            let _ = root.update_in(cx, |root, window, cx| {
                if blurred.get() || !source.membership_current(membership_epoch) || root.search_command_epoch != epoch
                    || root.query.read(cx).value().as_str() != query
                    || !projection.owns_row(&root.launcher_results, generation, index, &row)
                    || !root.search_catalog.providers.mkmacro.projection.as_ref()
                        .is_some_and(|current| Arc::ptr_eq(current, &projection))
                    || !root.mkmacro_search_enabled()
                    || !root.named_mkmacro_host_current(native, revision, &focus, window, cx)
                {
                    return;
                }
                let result = prepared.and_then(|prepared| {
                    anyhow::ensure!(root.mkmacro_playback.active_id().is_none(),
                        "A macro is already running.");
                    if let Some(view) = root.mkmacro.as_ref().map(|manager| manager.read(cx))
                        && view.open
                    {
                        anyhow::ensure!(!view.busy() && !view.close_prompt && view.authoring_confirmation.is_none()
                            && view.folder_operation.is_none(), "Finish the current macro operation before Run.");
                        if let Some(reason) = view.recording_review_block_reason() { anyhow::bail!(reason); }
                    }
                    if let Some(reason) = playback::shutdown_block_reason(&root.mkmacro_playback.lifetime)
                        .map_err(anyhow::Error::msg)? { anyhow::bail!(reason); }
                    let keyboard = if prepared.kind() == ExplicitRunKind::Keyboard {
                        let mount = root.mkmacro_playback.search_mount.attach();
                        let receipt = playback::KeyboardRun::capture(root, &mount, Some(native), &focus, window)?;
                        anyhow::ensure!(receipt.hand_back(), "The original macro keyboard target changed.");
                        Some(receipt)
                    } else { None };
                    root.mkmacro_playback.start(prepared, keyboard)
                });
                match result {
                    Ok(id) => {
                        root.mkmacro_playback.named_run = Some((id, query));
                        root.poll_mkmacro_run(id, cx);
                        if let Some(manager) = &root.mkmacro {
                            manager.update(cx, |_, cx| cx.notify());
                        }
                    }
                    Err(error) => root.launcher_search_error = Some(error.to_string()),
                }
                cx.notify();
            });
            drop(blur);
            drop(permit);
            drop(preparation);
        }).detach();
    }

    pub(in crate::gpui_frontend) fn named_mkmacro_status(
        &self, text_size: f32, cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let (id, query) = self.mkmacro_playback.named_run.as_ref()?;
        let id = *id;
        let active = self.mkmacro_playback.active_id() == Some(id);
        if !active && self.launcher_results.query != *query { return None; }
        let label = self.mkmacro_playback.status()?.to_owned();
        Some(div().id("mkmacro-search-status").flex().items_center().gap_2()
            .child(Label::new(label).text_size(px(text_size)))
            .when(active, |bar| bar.child(Button::new("mkmacro-search-stop")
                .label("Stop").small().tab_stop(true)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root.root_window == Some(window.window_handle())
                        && root.mkmacro_playback.active_id() == Some(id)
                        && !root.restart_admission.is_fenced()
                    {
                        root.mkmacro_playback.stop(id);
                        cx.notify();
                    }
                }))))
            .into_any_element())
    }
}

impl Projection {
    fn owns_row(&self, results: &LauncherSearchResults, generation: u64, index: usize, row: &Action) -> bool {
        self.command(&self.query, row).is_some()
            && results.resolve_result(generation, index, &self.query).is_some_and(|result|
                result.action == *row && matches!(result.origin, LauncherResultOrigin::Provider(name) if name == KEY))
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn mkmacro_search_preference_refreshes_only_stock_queries() {
        for query in ["MkMacro", " mkmacro  ", "mkmacro list", "mkmacro Delay kind:macro", "mkmacro !kind:folder"] {
            assert!(search_preference_affects(query), "{query}");
        }
        for query in ["", "macro list", "mkmacros", "test mkmacro", "mkmacro:run:5"] {
            assert!(!search_preference_affects(query), "{query}");
        }
    }

    #[::core::prelude::v1::test]
    fn mkmacro_search_preference_retires_pending_work_and_requires_a_fresh_projection() {
        let (_directory, lifetime, store) = fixture();
        let query = "mkmacro list";
        let initial = Arc::new(Projection::load(query.into(), store.clone()).unwrap());
        let mut provider = Provider { projection: Some(initial.clone()), ..Default::default() };
        let source = &lifetime.source;
        let (pending, issued) = source.prepare_membership_work();
        assert!(!provider.adopt_search_preference(true, source));
        assert!(source.membership_current(issued));
        assert_eq!(provider.search(query), initial.rows);
        assert!(provider.adopt_search_preference(false, source));
        assert!(!source.membership_current(issued));
        assert!(provider.projection.is_none());
        assert!(provider.search("mkmacro").is_empty());
        assert!(provider.search(query).is_empty());
        assert!(provider.adopt_search_preference(true, source));
        assert!(!source.membership_current(issued));
        assert!(source.membership_busy());
        assert_eq!(provider.search("mkmacro"), [opener("mkmacro").unwrap()]);
        assert!(provider.search(query).is_empty());
        drop(pending);
        assert!(!source.membership_busy());
        provider.projection = Some(Arc::new(Projection::load(query.into(), store).unwrap()));
        assert_eq!(provider.search(query), initial.rows);
    }

    #[::core::prelude::v1::test]
    fn membership_retirement_fences_preparation_until_it_drains() {
        let source = super::StoreSource::default();
        let (flight, epoch) = source.prepare_membership_work();
        assert!(source.membership_busy());
        assert!(source.membership_current(epoch));
        source.retire_membership();
        assert!(!source.membership_current(epoch));
        drop(flight);
        assert!(!source.membership_busy());
        let (fresh, next) = source.prepare_membership_work();
        assert!(source.membership_current(next));
        assert_ne!(epoch, next);
        drop(fresh);
        assert!(!source.membership_busy());
    }

    use super::*;
    use multi_launcher::mkmacro::{MKMACROS_FILE, MkKey, MkLauncherCommandPayload, MkMouseButton};
    use multi_launcher::plugin::Plugin;

    fn fixture() -> (tempfile::TempDir, playback::Lifetime, Arc<MkMacroStore>) {
        let directory = tempfile::tempdir().unwrap();
        let mut document = MkMacroDocument::default();
        for (name, action) in [
            ("Delay", MkAction::Delay(MkDelayPayload { fixed_ms: 60_000, ..Default::default() })),
            ("Recursion", MkAction::LauncherCommand(MkLauncherCommandPayload {
                query: "mkmacro list".into(), ..Default::default()
            })),
            ("Mouse", MkAction::MouseDown(MkMouseButton::Left)),
            ("Edit", MkAction::KeyPress(MkKey::Left)),
            ("Disabled", MkAction::Delay(Default::default())),
        ] {
            let id = add_macro(&mut document).unwrap();
            let item = document.macros.last_mut().unwrap();
            item.name = name.into();
            item.enabled = name != "Disabled";
            if !item.enabled { item.description = "Compass".into(); }
            item.steps.push(MkStep {
                id, action, enabled: true, repeat: 1, delay_after_ms: 0, breakpoint: false,
                metadata: Default::default(), on_error: Default::default(),
            });
        }
        std::fs::write(directory.path().join(MKMACROS_FILE), serde_json::to_vec_pretty(&document).unwrap()).unwrap();
        let lifetime = playback::Lifetime::default();
        let store = lifetime.source.open(directory.path().to_owned()).unwrap();
        (directory, lifetime, store)
    }

    #[::core::prelude::v1::test]
    fn radial_macro_requires_the_published_and_persisted_document() {
        let (directory, lifetime, store) = fixture();
        let snapshot = store.snapshot();
        let identity = multi_launcher::radial::dynamic::MacroDocumentSnapshot::new(snapshot.clone());
        assert!(radial_macro_source_current(true, &identity, Some(snapshot.clone())));
        assert!(!radial_macro_source_current(false, &identity, Some(snapshot.clone())));
        assert!(!radial_macro_source_current(true, &identity, None));
        let id = snapshot.macros[0].id;
        assert_eq!(lifetime.source.prepare_radial(&identity, id).unwrap().kind(), ExplicitRunKind::NoInput);
        let mut changed = snapshot.as_ref().clone();
        changed.macros[0].name = "Changed".into();
        std::fs::write(directory.path().join(MKMACROS_FILE), serde_json::to_vec_pretty(&changed).unwrap()).unwrap();
        assert!(lifetime.source.prepare_radial(&identity, id).is_err());
        store.save(changed).unwrap();
        assert!(lifetime.source.prepare_radial(&identity, id).is_err());
    }

    #[::core::prelude::v1::test]
    fn named_mkmacro_stock_projection_handles_disabled_rows_and_rejects_stale_publications() {
        let (directory, lifetime, store) = fixture();
        assert!(Arc::ptr_eq(&store, &lifetime.source.open(directory.path().to_owned()).unwrap()));
        let query = "mKmAcRo Compass";
        let projection = Arc::new(Projection::load(query.into(), store.clone()).unwrap());
        let mut provider = Provider { projection: Some(projection.clone()), ..Default::default() };
        let rows = provider.search(query);
        assert_eq!(rows, project_macro_search(&store.snapshot(), query));
        assert_eq!(rows.len(), 1);
        assert!(matches!(projection.command(query, &rows[0]), Some(MacroCommand::MkDialog)));
        assert!(projection.prepare(&rows[0]).is_err());
        assert!(projection.command("mkmacro list", &rows[0]).is_none());
        provider.configure(Some(&serde_json::json!({"enabled":false})));
        assert!(provider.search(query).is_empty());
        provider.configure(None);
        let (tx, rx) = std::sync::mpsc::channel();
        lifetime.source.bind(tx);
        // Even an identical save is a different publication and cannot reuse the old row.
        store.save(store.snapshot().as_ref().clone()).unwrap();
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        assert!(provider.search(query).is_empty());
        assert!(projection.command(query, &rows[0]).is_none());
    }

    #[::core::prelude::v1::test]
    fn named_mkmacro_exact_provider_row_generation_and_saved_profile_are_required() {
        let (_directory, _lifetime, store) = fixture();
        let query = "mkmacro list";
        let projection = Projection::load(query.into(), store.clone()).unwrap();
        let rows = &projection.rows;
        assert_eq!(rows.iter().map(|row| row.label.as_str()).collect::<Vec<_>>(),
            ["Delay", "Recursion", "Mouse", "Edit"]);
        assert_eq!(projection.prepare(&rows[0]).unwrap().kind(), ExplicitRunKind::NoInput);
        assert!(projection.prepare(&rows[1]).is_err());
        assert!(projection.prepare(&rows[2]).is_err());
        assert_eq!(projection.prepare(&rows[3]).unwrap().kind(), ExplicitRunKind::Keyboard);
        let mut forged = rows[0].clone();
        forged.desc.push('!');
        assert!(projection.prepare(&forged).is_err());
        let mut results = LauncherSearchResults::default();
        results.replace_test_actions(query.into(), rows.clone(), Default::default(), 5);
        let generation = results.generation;
        assert!(!projection.owns_row(&results, generation, 0, &rows[0]));
        results.actions[0].origin = LauncherResultOrigin::Provider(KEY.into());
        assert!(projection.owns_row(&results, generation, 0, &rows[0]));
        assert!(!projection.owns_row(&results, generation, 1, &rows[0]));
        results.selected = Some(0);
        results.actions[1].origin = LauncherResultOrigin::Provider(KEY.into());
        assert!(projection.owns_row(&results, generation, 1, &rows[1]));
        assert!(!projection.owns_row(&results, generation, 0, &rows[1]));
        assert!(!projection.owns_row(&results, generation + 1, 0, &rows[0]));
        assert!(!projection.owns_row(&results, generation, 0, &forged));
        let mut replacement = store.snapshot().as_ref().clone();
        replacement.macros[0].steps[0].action = MkAction::KeyPress(MkKey::Right);
        store.save(replacement).unwrap();
        assert!(!projection.owns_row(&results, generation, 0, &rows[0]));
        assert!(projection.prepare(&rows[0]).is_err());
    }

    #[::core::prelude::v1::test]
    fn named_mkmacro_run_uses_saved_store_and_exact_owner_stop_without_saving_draft() {
        let (directory, lifetime, store) = fixture();
        let path = directory.path().join(MKMACROS_FILE);
        let before = std::fs::read(&path).unwrap();
        let mut draft = diagnostics::Draft::default();
        let mut dirty = store.snapshot().as_ref().clone();
        dirty.macros[0].name = "Unsaved edit".into();
        draft.replace(dirty.clone());
        let projection = Projection::load("mkmacro list".into(), store.clone()).unwrap();
        let prepared = projection.prepare(&projection.rows[0]).unwrap();
        let pair = playback::runtime_for_store(&lifetime, store.clone());
        assert!(Arc::ptr_eq(pair.store(), &store));
        let mut owner = playback::Owner::new(lifetime.clone());
        let id = owner.start(prepared, None).unwrap();
        owner.stop(id + 1);
        assert_eq!(owner.status(), Some("Macro running."));
        owner.stop(id);
        assert_eq!(owner.status(), Some("Stopping macro…"));
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while owner.poll(id) {
            assert!(std::time::Instant::now() < deadline, "named run did not retire");
            std::thread::yield_now();
        }
        assert_eq!(owner.status(), Some("Macro stopped."));
        assert_eq!(owner.active_id(), None);
        assert_eq!(*draft, dirty);
        assert_eq!(std::fs::read(&path).unwrap(), before);
        playback::shutdown(&lifetime).unwrap();
    }
}
