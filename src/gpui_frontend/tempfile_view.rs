//! Retained Create Temp File editor; filesystem work belongs to the shared action.
use super::*;
use multi_launcher::commands::StorageCommand;
use multi_launcher::actions::tempfiles::{CreateAndOpenOutcome, PublishedReason};

pub(super) const WAIT: &str = "Wait for Create Temp File to finish.";
static NEXT_TOAST_ID: AtomicU64 = AtomicU64::new(u64::MAX);
const TITLE_HEIGHT: f32 = 43.0;
const COMPACT_TITLE: PreferredWindowSize = PreferredWindowSize { width: 204.0, height: TITLE_HEIGHT };
const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize { width: 360.0, height: 240.0 };

pub(super) fn current_provider(query: &str, action: &Action, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    search_providers::tempfile_rows(query, enabled, caps).contains(action)
        && matches!(parse_action(action), Ok(Command::Storage(StorageCommand::TempfileDialog)))
}

fn gesture_dialog_row_current(results: &LauncherSearchResults, query: &str, row: &LauncherSearchResult,
    generation: u64, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    use multi_launcher::common::query::{ActionFilterMetadata, action_matches_filters, split_action_filters};
    let (effective, filters) = split_action_filters(query);
    effective.trim().eq_ignore_ascii_case("tmp")
        && results.resolve_result(generation, 0, query).is_some_and(|first| first == *row
            && matches!(&first.origin, LauncherResultOrigin::Provider(name) if name == "tempfile")
            && action_matches_filters(&ActionFilterMetadata::from_action(&first.action), &filters)
            && current_provider(&effective, &first.action, enabled, caps))
}

impl RootWindow {
    pub(super) fn gesture_tempfile_dialog_current(&self, query: &str, row: &LauncherSearchResult,
        generation: u64, cx: &App) -> bool {
        !self.plugin_membership_uncertain && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "tempfile")
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_dialog_row_current(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }
}

#[derive(Clone)]
enum SearchReceipt { Bare(String, u64), List(String, u64) }
fn same_search(issued: Option<&SearchReceipt>, query: &str, generation: u64, list_revision: u64) -> bool {
    match issued {
        Some(SearchReceipt::Bare(raw, issued_generation)) => raw == query && *issued_generation == generation,
        Some(SearchReceipt::List(raw, revision)) => raw == query && *revision == list_revision,
        None => false,
    }
}
fn refresh_current_list(issued: Option<&SearchReceipt>, query: &str, generation: u64, list_revision: u64) -> bool {
    tempfile_search::list_query(query) && match issued {
        Some(SearchReceipt::List(raw, _)) if raw == query => same_search(issued, query, generation, list_revision),
        _ => true,
    }
}

pub(super) struct TempfileView {
    pub open: bool,
    pub pending: bool,
    root: WeakEntity<RootWindow>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    focus: FocusHandle,
    frame_focus: FocusHandle,
    title_focus: FocusHandle,
    resize_focus: FocusHandle,
    alias: Entity<InputState>,
    text: Entity<TextareaState>,
    body_scroll: ScrollHandle,
    feedback: Option<String>,
    focus_guard: Option<Subscription>,
    size: multi_launcher::settings::PreferredWindowSize,
    body_viewport_height: f32,
    collapsed: bool,
}

impl TempfileView {
    fn new(root: WeakEntity<RootWindow>, size: multi_launcher::settings::PreferredWindowSize, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        Self { open: true, pending: false, root, owner, mount, host: window.window_handle(), focus: cx.focus_handle(),
            frame_focus: cx.focus_handle(), title_focus: cx.focus_handle(), resize_focus: cx.focus_handle(),
            alias: cx.new(|cx| InputState::new(window, cx)),
            text: cx.new(|cx| TextareaState::new(window, cx)),
            body_scroll: ScrollHandle::default(), feedback: None, focus_guard: None, size,
            body_viewport_height: (size.height - 200.0).max(32.0), collapsed: false }
    }
    pub(super) fn floating_mount_identity(&self) -> floating_workspace::MountIdentity {
        floating_workspace::MountIdentity { generation: self.mount.generation(), session_epoch: self.mount.owner_identity() }
    }
    pub(super) fn floating_mount_is_current(&self, mount: floating_workspace::MountIdentity) -> bool {
        self.open && self.mount.is_current() && self.mount.generation() == mount.generation && self.mount.owner_identity() == mount.session_epoch
    }
    pub(super) fn floating_focus_handle(&self) -> FocusHandle { self.frame_focus.clone() }
    pub(super) fn title_focus_handle(&self) -> FocusHandle { self.title_focus.clone() }
    pub(super) fn resize_focus_handle(&self) -> FocusHandle { self.resize_focus.clone() }
    pub(super) fn preferred_size(&self) -> multi_launcher::settings::PreferredWindowSize { self.size }
    pub(super) fn owns_floating_focus(&self, window: &Window, cx: &App) -> bool {
        self.frame_focus.is_focused(window) || self.frame_focus.contains_focused(window, cx)
            || self.focus.is_focused(window) || self.focus.contains_focused(window, cx)
            || self.title_focus.is_focused(window) || self.title_focus.contains_focused(window, cx)
            || self.resize_focus.is_focused(window)
    }
    pub(super) fn ensure_floating_focus(&self, window: &mut Window, cx: &mut App) {
        if self.owns_floating_focus(window, cx) { return; }
        if self.collapsed { self.title_focus.focus(window, cx); }
        else { self.alias.focus_handle(cx).focus(window, cx); }
    }
    pub(super) fn resize_focus_is_focused(&self, window: &Window) -> bool { self.resize_focus.is_focused(window) }
    pub(super) fn focus_resize(&self, window: &mut Window, cx: &mut App) { self.resize_focus.focus(window, cx); }
    pub(super) fn collapsed(&self) -> bool { self.collapsed }
    pub(super) fn toggle_collapsed(&mut self, mount: floating_workspace::MountIdentity) {
        if self.floating_mount_is_current(mount) { self.collapsed = !self.collapsed; }
    }
    pub(super) fn set_body_viewport_height(&mut self, height: f32, mount: floating_workspace::MountIdentity, cx: &mut Context<Self>) {
        let height = height.max(32.0);
        if self.floating_mount_is_current(mount) && self.body_viewport_height != height {
            self.body_viewport_height = height;
            cx.notify();
        }
    }
    pub(super) fn close_for_workspace(&mut self, mount: floating_workspace::MountIdentity, window: &Window, cx: &App) -> Option<bool> {
        if !self.open || self.pending || !self.floating_mount_is_current(mount) || self.host.window_id() != window.window_handle().window_id() { return None; }
        let owns_focus = self.owns_floating_focus(window, cx);
        self.open = false;
        self.owner.retire();
        Some(owns_focus)
    }
    pub(super) fn restart_draft(&self, cx: &App) -> Option<(String, String)> {
        if !self.open { return None; }
        let alias = self.alias.read(cx).value().to_string();
        let text = self.text.read(cx).value().to_string();
        (!alias.is_empty() || !text.is_empty()).then_some((alias, text))
    }
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mount = self.floating_mount_identity();
        let Some(owns_focus) = self.close_for_workspace(mount, window, cx) else { return; };
        let _ = self.root.update(cx, |root, cx| {
            let key = floating_workspace::FloatingWindowKey::TempfileCreate;
            let current_frame = root.floating_workspace.is_mounted(key, mount);
            if current_frame { root.floating_workspace.unmount(key); }
            if current_frame && owns_focus && window.is_window_active() && !window.has_active_dialog(cx)
                && root.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)) {
                root.query.focus_handle(cx).focus(window, cx);
            }
            cx.notify();
        });
        cx.notify();
    }
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.pending || !self.mount.is_current() || self.host.window_id() != window.window_handle().window_id()
            || !window.is_window_active() || window.has_active_dialog(cx)
            || !(self.focus.is_focused(window) || self.focus.contains_focused(window, cx)) { return; }
        let alias = self.alias.read(cx).value().to_string();
        if alias.trim().is_empty() { self.feedback = Some("Enter an alias.".into()); cx.notify(); return; }
        let Some(focus) = window.focused(cx) else { return; };
        let host = self.host;
        let receipt = self.mount.clone();
        let Some((permit, admission, visibility, revision, native, issued_search)) = self.root.update(cx, |root, cx| {
            let native = root.native_window?;
            if root.root_window.is_none_or(|handle| handle.window_id() != host.window_id())
                || current_foreground_identity() != Some(native.identity)
                || !root.external_owner_is_current(Some(&focus), window, cx) { return None; }
            let permit = root.restart_admission.admit()?;
            let query = root.query.read(cx).value().to_string();
            let issued_search = if tempfile_search::list_query(&query) && tempfile_search::enabled(root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref()) {
                Some(SearchReceipt::List(query, root.tempfile_search.revision()))
            } else if search_providers::tempfile_rows(&query, root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref()).iter().any(|action| action.action == "tempfile:dialog") {
                Some(SearchReceipt::Bare(query, root.launcher_results.generation))
            } else { None };
            Some((permit, root.restart_admission.clone(), root.root_visibility.clone(),
                root.root_visibility.request_revision.load(Ordering::Acquire), native, issued_search))
        }).ok().flatten() else { return; };
        let text = self.text.read(cx).value().to_string();
        let lease = Arc::new(AtomicBool::new(true));
        let focus_lease = lease.clone();
        self.focus_guard = Some(cx.on_blur(&focus, window, move |_, _, _| focus_lease.store(false, Ordering::Release)));
        let _ = self.root.update(cx, |root, _| root.external_launch.set_snippet_preview_lease(lease.clone()));
        let worker_lease = lease.clone();
        self.pending = true;
        self.feedback = None;
        self.alias.update(cx, |input, cx| input.set_readonly(true, cx));
        self.text.update(cx, |input, cx| input.set_readonly(true, cx));
        let worker_receipt = receipt.clone();
        let worker_visibility = visibility.clone();
        let task = cx.background_executor().spawn(async move {
            multi_launcher::actions::tempfiles::create_and_open_checked(&alias, &text, || {
                worker_lease.load(Ordering::Acquire) && worker_receipt.is_current() && !admission.is_fenced()
                    && json_utility::native_host_current(&worker_visibility, revision, Some(native), false)
                    && current_foreground_identity() == Some(native.identity)
            })
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let outcome = task.await;
            let Some(entity) = weak.upgrade() else { return; };
            let fallback = receipt.clone();
            let fallback_lease = lease.clone();
            let ack = update_kit_window_content(host, &entity, cx, |view, window, cx| {
                    if !view.open || !receipt.is_current() || !receipt.matches(&view.mount)
                        || view.host.window_id() != window.window_handle().window_id() { return; }
                    view.pending = false;
                    view.focus_guard = None;
                    let _ = view.root.update(cx, |root, _| root.external_launch.clear_snippet_preview_lease(&lease));
                    view.alias.update(cx, |input, cx| input.set_readonly(false, cx));
                    view.text.update(cx, |input, cx| input.set_readonly(false, cx));
                    match outcome {
                        Ok(CreateAndOpenOutcome::Opened(path)) => {
                            let owns_focus = view.owns_floating_focus(window, cx);
                            let workspace_mount = view.floating_mount_identity();
                            view.open = false; view.owner.retire();
                            let _ = view.root.update(cx, |root, cx| {
                                let key = floating_workspace::FloatingWindowKey::TempfileCreate;
                                let current_frame = root.floating_workspace.is_mounted(key, workspace_mount);
                                if current_frame { root.floating_workspace.unmount(key); }
                                let query = root.query.read(cx).value().to_string();
                                let host_current = root.root_window.is_some_and(|current| current.window_id() == host.window_id())
                                    && root.native_window == Some(native)
                                    && json_utility::native_host_current(&visibility, revision, Some(native), false);
                                let same_bare = same_search(issued_search.as_ref(), &query, root.launcher_results.generation, root.tempfile_search.revision())
                                    && search_providers::tempfile_rows(&query, root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref()).iter().any(|action| action.action == "tempfile:dialog");
                                let live_list = root.launcher_results.query == query && tempfile_search::enabled(root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref())
                                    && refresh_current_list(issued_search.as_ref(), &query, root.launcher_results.generation, root.tempfile_search.revision());
                                if host_current && (same_bare || live_list) {
                                    if root.external_launch_preferences.enable_toasts {
                                        let name = path.file_name().unwrap_or_else(|| path.as_os_str()).to_string_lossy();
                                        root.external_notification(NEXT_TOAST_ID.fetch_sub(1, Ordering::Relaxed), 0, format!("Created {name}"), false,
                                            root.external_launch_preferences.toast_duration, window, cx);
                                    }
                                    root.refresh_launcher_results_with_viewport(query, false, cx);
                                }
                                if current_frame && host_current && owns_focus && !window.has_active_dialog(cx) {
                                    root.query.focus_handle(cx).focus(window, cx);
                                }
                            });
                        }
                        Ok(CreateAndOpenOutcome::Published { path, reason }) => {
                            let detail = match reason { PublishedReason::Superseded => "opening was superseded", PublishedReason::Changed => "the file changed before opening", PublishedReason::OpenFailed => "the associated application could not be opened" };
                            view.feedback = Some(format!("File created at {} but {detail}.", path.display()));
                            let _ = view.root.update(cx, |root, cx| {
                                let query = root.query.read(cx).value().to_string();
                                if root.root_window.is_some_and(|current| current.window_id() == host.window_id())
                                    && root.native_window == Some(native)
                                    && json_utility::native_host_current(&visibility, revision, Some(native), false)
                                    && root.launcher_results.query == query
                                    && refresh_current_list(issued_search.as_ref(), &query, root.launcher_results.generation, root.tempfile_search.revision())
                                    && tempfile_search::enabled(root.enabled_plugins.as_ref(), root.enabled_capabilities.as_ref()) {
                                    root.refresh_launcher_results_with_viewport(query, false, cx);
                                }
                            });
                        }
                        Err(error) => view.feedback = Some(format!("Could not create temp file: {error}")),
                    }
                    let _ = view.root.update(cx, |root, cx| {
                        if root.restart_status.as_deref() == Some(WAIT) { root.restart_status = None; }
                        cx.notify();
                    });
                    cx.notify();
            });
            if ack.is_err() {
                let _ = entity.update(cx, |view, cx| {
                    if view.pending && fallback.is_current() && fallback.matches(&view.mount) {
                        view.pending = false;
                        view.focus_guard = None;
                        view.alias.update(cx, |input, cx| input.set_readonly(false, cx));
                        view.text.update(cx, |input, cx| input.set_readonly(false, cx));
                        view.feedback = Some("Create Temp File finished, but the window is unavailable. Check the temp directory before retrying.".into());
                        let _ = view.root.update(cx, |root, cx| {
                            root.external_launch.clear_snippet_preview_lease(&fallback_lease);
                            if root.restart_status.as_deref() == Some(WAIT) { root.restart_status = None; }
                            cx.notify();
                        });
                        cx.notify();
                    }
                });
            }
        }).detach();
        cx.notify();
    }
}

impl Render for TempfileView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let save = self.mount.clone();
        let cancel = self.mount.clone();
        let palette = appearance::current(cx).palette;
        let surface = appearance::to_hsla(palette.window_surface);
        let mut body = div().id("tempfile-form-scroll")
            .flex().flex_col().flex_1().min_h_0().min_w_0().gap(px(3.))
            .overflow_y_scroll().track_scroll(&self.body_scroll)
            .child(div().flex().flex_wrap().flex_shrink_0().items_center().gap_x(px(6.)).gap_y(px(7.))
                .child(div().flex().items_center().h(px(27.))
                    .child(Label::new("Alias").id("tempfile-alias-label").text_sm()))
                .child(div().w(px(320.)).max_w_full().flex_shrink_0()
                    .child(Input::new(&self.alias).small().bg(surface)
                        .readonly(self.pending).aria_label("Alias"))))
            .child(div().pb(px(3.)).flex_shrink_0()
                .child(Label::new("Save creates a text file and opens it in its associated application.")
                    .id("tempfile-create-help").text_size(px(11.)).line_height(px(14.))
                    .text_color(appearance::to_hsla(palette.primary_text)).opacity(0.72)))
            .child(Label::new("Text").id("tempfile-text-label").text_sm().line_height(px(17.)))
            .child(div().id("tempfile-text-viewport").h(px(self.body_viewport_height)).flex_shrink_0().overflow_hidden()
                .child(Textarea::new(&self.text).h_full().bg(surface).readonly(self.pending).aria_label("Text")));
        if let Some(message) = &self.feedback {
            body = body.child(Label::new(message.clone()).id("tempfile-create-feedback"));
        }
        let footer = div().flex().flex_shrink_0().gap(px(6.)).pt(px(6.))
            .border_t_1().border_color(appearance::to_hsla(palette.control_border))
            .child(Button::new("tempfile-save").label("Save").small().h(px(28.)).disabled(self.pending).on_click(cx.listener(move |view, _, window, cx| {
                if save.is_current() && save.matches(&view.mount) { view.save(window, cx); }
            })))
            .child(Button::new("tempfile-cancel").label("Cancel").small().h(px(28.)).disabled(self.pending).on_click(cx.listener(move |view, _, window, cx| {
                if cancel.is_current() && cancel.matches(&view.mount) { view.cancel(window, cx); }
            })));
        div().id("tempfile-form").track_focus(&self.focus).size_full()
            .min_h_0().min_w_0().flex().flex_col().p(px(8.))
            .child(body).child(footer)
    }
}

impl RootWindow {
    fn gesture_tempfile_dock_mount(&self, host: WindowId, owner: gpui::EntityId, cx: &App)
        -> Option<Option<floating_workspace::MountIdentity>> {
        let key = floating_workspace::FloatingWindowKey::TempfileCreate;
        let mount = match self.tempfile_view.as_ref() {
            Some(view) => {
                let view = view.read(cx);
                if view.pending || !view.root.upgrade().is_some_and(|root| root.entity_id() == owner) { return None; }
                if view.open {
                    let mount = view.floating_mount_identity();
                    if view.host.window_id() != host || !view.floating_mount_is_current(mount) { return None; }
                    Some(mount)
                } else { None }
            }
            None => None,
        };
        (self.floating_workspace.mounted_identity(key) == mount).then_some(mount)
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_tempfile(&mut self, receipt: gesture_query::GestureTempfileOpenReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let (Some(native), Some(focus)) = (self.native_window, window.focused(cx)) else { return; };
        let owner = cx.entity().entity_id();
        let host = window.window_handle().window_id();
        if !receipt.current(self, cx) || !self.floating_workspace_host_is_current()
            || self.root_window.is_none_or(|root| root.window_id() != host)
            || checked_native_window(window).ok().flatten() != Some(native) || current_foreground_identity() != Some(native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(Some(&focus), window, cx)
            || self.gesture_tempfile_dock_mount(host, owner, cx).is_none() { return; }
        let Some(_permit) = self.restart_admission.admit() else { return; };
        let claimed = self.restart_admission.claim_if_unfenced(|| self.root_visibility.claim_without_visibility_request(||
            receipt.claim_admitted(&self.root_visibility))).flatten();
        if claimed != Some(true) { return; }
        // Open retains an existing live form. Saving remains an explicit action.
        self.open_tempfile(window, cx);
        let Some(mount) = self.gesture_tempfile_dock_mount(host, owner, cx).flatten() else { return; };
        let Some(view) = self.tempfile_view.clone() else { return; };
        let root = cx.weak_entity();
        window.on_next_frame(move |window, app| {
            let Some(root) = root.upgrade() else { return; };
            if !receipt.current(root.read(app), app) || !window.is_window_active() || window.has_active_dialog(app)
                || window.has_active_prompt() || checked_native_window(window).ok().flatten() != Some(native)
                || current_foreground_identity() != Some(native.identity) { return; }
            let root = root.read(app);
            if root.root_menu_or_dialog_open(&window.context_stack()) { return; }
            let key = floating_workspace::FloatingWindowKey::TempfileCreate;
            if root.gesture_tempfile_dock_mount(host, owner, app) != Some(Some(mount))
                || !root.tempfile_view.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
                || !root.floating_workspace_mount_is_current(key, mount, app) { return; }
            if root.floating_workspace.focused_window() != Some(key) || !view.read(app).owns_floating_focus(window, app) {
                tracing::debug!("Gesture Create Temp File focus did not settle");
            }
        });
    }

    pub(super) fn open_tempfile(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced() || window.has_active_dialog(cx) || !window.is_window_active() { return; }
        if let Some(view) = self.tempfile_view.as_ref().filter(|view| view.read(cx).open) {
            let mount = view.read(cx).floating_mount_identity();
            let key = floating_workspace::FloatingWindowKey::TempfileCreate;
            self.floating_workspace.mount(key, mount);
            self.raise_floating_workspace_window(key, mount, window, cx);
            cx.notify();
            return;
        }
        let key = UtilityToolKey::parse("create-tempfile").ok();
        let size = key.map(|key| {
            let mut store = self.utility_size_store.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            store.track_key(key);
            match store.preference(key) {
                multi_launcher::settings::UtilitySizePreference::Preferred(size) => size,
                _ => DEFAULT_SIZE,
            }
        }).unwrap_or(DEFAULT_SIZE);
        let root = cx.entity().downgrade();
        let view = cx.new(|cx| TempfileView::new(root, size, window, cx));
        view.read(cx).alias.focus_handle(cx).focus(window, cx);
        self.tempfile_view = Some(view);
        let Some(view) = self.tempfile_view.as_ref() else { return; };
        let mount = view.read(cx).floating_mount_identity();
        let key = floating_workspace::FloatingWindowKey::TempfileCreate;
        self.floating_workspace.mount(key, mount);
        self.raise_floating_workspace_window(key, mount, window, cx);
        cx.notify();
    }
}

pub(super) fn render_current_floating_frame(
    root: &mut RootWindow,
    window: &Window,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.tempfile_view.as_ref()?.clone();
    if !view.read(cx).open { return None; }
    let key = floating_workspace::FloatingWindowKey::TempfileCreate;
    let mount = view.read(cx).floating_mount_identity();
    if !root.floating_workspace_mount_is_current(key, mount, cx) { return None; }
    let preferred = root.floating_workspace.preferred_size(key, view.read(cx).preferred_size());
    let collapsed = view.read(cx).collapsed();
    let fitted = root.floating_workspace.fit_client_window_with_compact_title(
        key, preferred, collapsed.then_some(COMPACT_TITLE),
    )?;
    let capture_geometry = if collapsed || fitted.requested.height < fitted.fitted.height {
        fitted.drag_visible_size()
    } else {
        fitted
    };
    let title_capture = root.floating_workspace.reserve_capture(key, mount, floating_workspace::PointerKind::Move)?;
    let resize_capture = root.floating_workspace.reserve_capture(key, mount, floating_workspace::PointerKind::Resize)?;
    let focused = view.read(cx).owns_floating_focus(window, cx);
    let pane_focus = view.read(cx).floating_focus_handle();
    let title_focus = view.read(cx).title_focus_handle();
    let resize_focus = view.read(cx).resize_focus_handle();
    let pending = view.read(cx).pending;
    if !collapsed {
        view.update(cx, |view, cx| view.set_body_viewport_height(fitted.fitted.height - 200.0, mount, cx));
    }
    let title = floating_workspace::pointer_region(
        div().id("create-tempfile-drag").role(Role::Group)
            .aria_label("Create Temp File title bar drag region")
            .flex().flex_1().h_full().min_w_0().px(px(9.)).items_center().justify_center()
            .child(Label::new("Create Temp File").id("create-tempfile-title")
                .text_size(px(17.)).min_w_0().max_w_full().truncate()),
        title_capture, capture_geometry, cx,
    );
    let collapse = view.clone();
    let title = div().id("create-tempfile-titlebar").w_full().h(px(TITLE_HEIGHT))
        .flex().flex_shrink_0().items_center().px(px(4.))
        .bg(appearance::to_hsla(if focused { palette.control_active_fill } else { palette.panel_surface }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(Button::new("create-tempfile-collapse")
            .child(Label::new(if collapsed { "▶" } else { "▼" }).id("create-tempfile-collapse-glyph").text_size(px(14.)))
            .accessibility_label(if collapsed { "Expand Create Temp File" } else { "Collapse Create Temp File" })
            .small().ghost().w(px(28.)).px_0().track_focus(&title_focus).tab_stop(true)
            .disabled(pending)
            .on_click(cx.listener(move |root, _, window, cx| {
                if window.has_active_dialog(cx) || !root.floating_workspace_host_is_current()
                    || !root.floating_workspace_mount_is_current(key, mount, cx)
                {
                    return;
                }
                collapse.update(cx, |view, cx| {
                    if !view.pending && view.host.window_id() == window.window_handle().window_id() {
                        view.toggle_collapsed(mount);
                        view.title_focus.focus(window, cx);
                        cx.notify();
                    }
                });
            })))
        .child(title)
        .child(Button::new("create-tempfile-close")
            .child(Label::new("×").id("create-tempfile-close-glyph").text_size(px(20.)))
            .accessibility_label("Close Create Temp File")
            .small().ghost().w(px(28.)).px_0().disabled(pending)
            .on_click(cx.listener(move |root, _, window, cx| {
                root.close_tempfile_floating_form(key, mount, false, window, cx);
            })));
    let grip_color = appearance::to_hsla(palette.control_border);
    let grip = floating_workspace::pointer_region(
        div().id("create-tempfile-resize").absolute().right_0().bottom_0().size(px(18.))
            .cursor(CursorStyle::ResizeUpLeftDownRight).role(Role::Button)
            .aria_label("Resize Create Temp File").track_focus(&resize_focus).tab_index(0)
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(key, mount, event.keystroke.key.as_str(), window, cx)
                {
                    cx.stop_propagation();
                }
            }))
            .child(canvas(|_, _, _| (), move |bounds, _, window, _| {
                let edge = bounds.bottom_right() - point(px(2.), px(2.));
                for length in [4., 8., 12.] {
                    let mut mark = gpui::PathBuilder::stroke(px(1.));
                    mark.move_to(edge - point(px(length), px(0.)));
                    mark.line_to(edge - point(px(0.), px(length)));
                    if let Ok(mark) = mark.build() {
                        window.paint_path(mark, grip_color);
                    }
                }
            }).absolute().inset_0()),
        resize_capture, capture_geometry, cx,
    );
    Some(floating_workspace::floating_frame(
        "tempfile-create-frame".into(), "Create Temp File",
        fitted.relative_to(root.root_scroll.bounds().origin),
        appearance::to_hsla(palette.window_surface),
        appearance::to_hsla(palette.control_border),
        metrics.corner_radius, title,
        div().relative().flex().flex_1().min_h_0().min_w_0().overflow_hidden()
            .when(!collapsed, |body| body.child(view).children((!pending).then_some(grip))),
    ).track_focus(&pane_focus).into_any_element())
}

#[cfg(test)]
mod tests {
    use super::{same_search, refresh_current_list, SearchReceipt};

    #[::core::prelude::v1::test]
    fn gesture_dialog_requires_exact_filtered_first_stock_row() {
        use super::{gesture_dialog_row_current, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        use std::collections::{HashMap, HashSet};
        let action = super::search_providers::tempfile_rows("tmp", None, None).remove(0);
        let row = LauncherSearchResult { action, origin: LauncherResultOrigin::Provider("tempfile".into()),
            display_label: None, hide_description: false };
        for query in ["tmp", "TmP kind:tempfile", "tmp id:tempfile:dialog"] {
            let mut results = LauncherSearchResults::default();
            results.query = query.into(); results.generation = 7; results.actions = vec![row.clone()];
            assert!(gesture_dialog_row_current(&results, query, &row, 7, None, None));
            assert!(!gesture_dialog_row_current(&results, query, &row, 6, None, None));
            assert!(!gesture_dialog_row_current(&results, query, &row, 7, Some(&HashSet::new()), None));
            let caps = HashMap::from([("tempfile".into(), Vec::new())]);
            assert!(!gesture_dialog_row_current(&results, query, &row, 7, None, Some(&caps)));
            let mut forged = row.clone(); forged.action.label.push('!');
            results.actions = vec![forged.clone()];
            assert!(!gesture_dialog_row_current(&results, query, &forged, 7, None, None));
            forged = row.clone(); forged.origin = LauncherResultOrigin::Saved;
            results.actions = vec![forged.clone(), row.clone()];
            assert!(!gesture_dialog_row_current(&results, query, &row, 7, None, None));
            assert!(!gesture_dialog_row_current(&results, query, &forged, 7, None, None));
        }
        for query in ["tmp new", "tmp open", "tmp list", "tmp clear", "tmp !id:tempfile:dialog"] {
            let mut results = LauncherSearchResults::default();
            results.query = query.into(); results.generation = 7; results.actions = vec![row.clone()];
            assert!(!gesture_dialog_row_current(&results, query, &row, 7, None, None));
        }
    }
    #[test]
    fn success_receipt_never_refreshes_a_later_query_or_generation() {
        let issued = SearchReceipt::Bare("tmp".to_owned(), 12);
        assert!(same_search(Some(&issued), "tmp", 12, 2));
        assert!(!same_search(Some(&issued), "calc 1+1", 12, 2));
        assert!(!same_search(Some(&issued), "tmp", 13, 2));
        assert!(!same_search(None, "tmp", 12, 2));
        let list = SearchReceipt::List("tmp list café".to_owned(), 7);
        assert!(same_search(Some(&list), "tmp list café", 99, 7));
        assert!(!same_search(Some(&list), "tmp list café", 99, 8));
        assert!(refresh_current_list(Some(&list), "tmp list other", 99, 8));
        assert!(!refresh_current_list(Some(&list), "calc 1+1", 99, 8));
    }
}
