//! Retained read-only Duplicate Finder over the shared scanner and report.
use gpui_kit::component::{ActiveTheme as _, Icon, IconName};
mod floating;
mod actions;
mod jump;

#[derive(Clone, Copy, Debug)]
struct BodyLayout {
    roots: f32,
    diagnostics: f32,
    results: f32,
}

fn body_layout(height: f32) -> BodyLayout {
    let height = height.max(0.);
    BodyLayout {
        roots: (height * 0.16).min(72.),
        diagnostics: (height * 0.22).min(96.),
        results: height * 0.4,
    }
}
pub(super) use floating::{DEFAULT_SIZE, KEY as FLOATING_KEY, MAX_SIZE, MIN_SIZE, render_current_frame};
use super::*;
use super::utility_host::ColdUtilityOrigin;
use gpui_kit::EntityInputHandler;
use multi_launcher::duplicate_finder::{DuplicateFinder, DuplicateFinderCounts, DuplicateFinderReport, DuplicateFinderRow, DuplicateFinderTotals,
    DuplicateFinderSessionError, DuplicateFinderStatus, MAX_ROOTS, MAX_ROOT_PATH_BYTES, encoded_root_path_bytes};
use multi_launcher::plugin::Plugin;

pub(super) const WAIT: &str = "Wait for Duplicate Finder to finish.";

pub(super) fn current_provider(query: &str, action: &Action, enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>) -> bool {
    enabled.is_none_or(|set| set.contains("duplicate_finder"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "duplicate_finder")
        && action.args.is_none() && matches!(parse_action(action), Ok(Command::Dialog(DialogCommand::DuplicateFinder)))
        && super::search_providers::search_routed(
            [&multi_launcher::plugins::duplicate_finder::DuplicateFinderPlugin as &dyn Plugin], query, enabled, capabilities)
            .into_iter().any(|(name, row)| name == "duplicate_finder" && row == *action)
}

fn add_root(roots: &mut Vec<PathBuf>, path: PathBuf) -> Result<(), &'static str> {
    if path.as_os_str().is_empty() { return Err("Enter or choose a folder before adding it."); }
    if roots.len() >= MAX_ROOTS { return Err("Select no more than 32 folder roots per scan."); }
    let used = roots.iter().map(|root| encoded_root_path_bytes(root)).fold(0usize, usize::saturating_add);
    if used.saturating_add(encoded_root_path_bytes(&path)) > MAX_ROOT_PATH_BYTES { return Err("Selected root paths exceed the 2 MiB selection limit."); }
    if roots.iter().any(|root| root == &path) { return Err("That exact folder path is already selected."); }
    roots.push(path); Ok(())
}
fn receipt_current(mount: &utility_mount::MountReceipt, issued: u64, current: u64, open: bool, host: bool) -> bool {
    mount.is_current() && issued == current && open && host
}

fn diagnostics_heading(diagnostic_count: usize, truncated: bool) -> Option<String> {
    if diagnostic_count == 0 {
        return None;
    }
    let count = diagnostic_count + usize::from(truncated);
    Some(format!("Diagnostics ({count})"))
}

fn root_status_label(status: &str) -> &str {
    match status {
        "Pending" => "pending",
        "Scanning" => "scanning",
        "Complete" => "complete",
        "Partial" => "partial",
        "InvalidRoot" => "invalid root",
        "Inaccessible" => "inaccessible",
        "UnsupportedIdentity" => "unsupported identity",
        "ChangedDuringScan" => "changed during scan",
        "ResourceLimit" => "resource limit",
        "Cancelled" => "cancelled",
        "SkippedOverlap" => "skipped overlapping root",
        "SkippedEquivalent" => "skipped equivalent root",
        other => other,
    }
}

fn scan_summary(status: DuplicateFinderStatus, busy: bool, totals: DuplicateFinderTotals) -> String {
    use DuplicateFinderStatus::*;
    let heading = match status {
        Idle => return "Ready. Select folders, then start a scan.".into(),
        Scanning => return "Scanning…".into(),
        Complete if totals.verified_groups == 0 && totals.identity_unverified_matches == 0 =>
            return "Scan complete. No byte-identical groups were found.".into(),
        Complete => "Scan complete",
        Partial => "Partial results · some entries or content could not be confirmed",
        Cancelled => {
            let next = if busy {
                "The worker is still draining. Start remains unavailable until it retires."
            } else {
                "Start a new scan when ready."
            };
            return format!("Cancelled. No results were published for this scan. {next}");
        }
        Failed => return "Scan failed.".into(),
        Closed => return "Duplicate Finder closed.".into(),
    };
    format!("{heading} · {} verified groups · {} distinct files · {} logical duplicate bytes (not recoverable disk space) · {} identity-unverified matches",
        totals.verified_groups, totals.verified_files, totals.logical_duplicate_bytes, totals.identity_unverified_matches)
}

fn root_summary(path: &std::path::Path, status: &str, counts: DuplicateFinderCounts) -> String {
    let heading = format!("{} · {}", path.to_str().unwrap_or("<unrepresentable selected root>"), root_status_label(status));
    if counts.inaccessible == 0 && counts.reparse_excluded == 0 && counts.cloud_excluded == 0 {
        return heading;
    }
    format!("{heading} · {} inaccessible · {} reparse excluded · {} cloud placeholders excluded",
        counts.inaccessible, counts.reparse_excluded, counts.cloud_excluded)
}

struct DiagnosticsPresentation {
    attached_expanded: bool,
    popout_expanded: bool,
    attached_scroll: ScrollHandle,
    popout_scroll: ScrollHandle,
}

impl DiagnosticsPresentation {
    fn new() -> Self {
        Self {
            attached_expanded: false,
            popout_expanded: false,
            attached_scroll: ScrollHandle::new(),
            popout_scroll: ScrollHandle::new(),
        }
    }

    fn expanded(&self, popout: bool) -> bool {
        if popout { self.popout_expanded } else { self.attached_expanded }
    }

    fn toggle(&mut self, popout: bool) {
        if popout {
            self.popout_expanded = !self.popout_expanded;
        } else {
            self.attached_expanded = !self.attached_expanded;
        }
    }

    fn scroll(&self, popout: bool) -> &ScrollHandle {
        if popout { &self.popout_scroll } else { &self.attached_scroll }
    }

    fn reset_report(&mut self) {
        self.attached_expanded = false;
        self.popout_expanded = false;
        self.attached_scroll = ScrollHandle::new();
        self.popout_scroll = ScrollHandle::new();
    }
}

pub(super) struct DuplicateFinderView {
    pub(super) open: bool,
    pub(super) root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    pub(super) native: Option<NativeWindow>,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    pub(super) presentation_error: Option<String>,
    pub(super) geometry_error: Option<String>,
    visibility: RootVisibility,
    pub(super) admission: Arc<RestartAdmission>,
    owner: utility_mount::MountOwner,
    pub(super) mount: utility_mount::MountReceipt,
    session: Arc<DuplicateFinder>,
    wake: Arc<HashWakeSignal>,
    permit: Option<EffectPermit>,
    pending_action: Option<actions::PendingAction>,
    editor: Entity<InputState>,
    editor_host: WindowId,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    prepared_editor: Option<(Entity<InputState>, InputTransferReceipt)>,
    roots: Vec<PathBuf>,
    roots_revision: u64,
    picker: bool,
    picker_attempt: u64,
    reopening: bool,
    report: Option<Arc<DuplicateFinderReport>>,
    diagnostics_presentation: DiagnosticsPresentation,
    scroll: gpui_kit::UniformListScrollHandle,
    body_scroll: ScrollHandle,
    body_height: f32,
    jump: Option<std::rc::Rc<std::cell::RefCell<jump::Panel>>>,
    message: Option<String>,
}
impl DuplicateFinderView {
    fn new(window: &mut Window, cx: &mut Context<Self>, root: WeakEntity<RootWindow>, native: Option<NativeWindow>,
        visibility: RootVisibility, admission: Arc<RestartAdmission>, activity: multi_launcher::activity::ActivityCenter) -> Self {
        let wake = Arc::new(HashWakeSignal::default()); let signal = wake.clone();
        let session = Arc::new(DuplicateFinder::new(move || signal.notify(), activity));
        let owner = utility_mount::MountOwner::default(); let mount = owner.attach();
        let weak = cx.entity().downgrade(); let receiver = wake.clone();
        cx.spawn(async move |_, cx| {
            while receiver.wait().await {
                if weak.update(cx, |view, cx| {
                    if view.open && view.reopening {
                        match view.session.reopen() {
                            Ok(()) => { view.reopening = false; view.message = None; view.report = None; }
                            Err(DuplicateFinderSessionError::WorkerRetiring) => {}
                            Err(error) => { view.reopening = false; view.message = Some(format!("Could not reopen Duplicate Finder: {error}")); }
                        }
                    }
                    if !view.session.view().busy() { view.permit = None; }
                    if !view.busy() {
                        let root = view.root.clone();
                        cx.spawn(async move |_, cx| { let _ = root.update(cx, |root, cx| {
                            if root.duplicate_finder_view.as_ref().is_some_and(|view| view.read(cx).busy()) { return; }
                            if root.launcher_search_error.as_deref() == Some(WAIT) { root.launcher_search_error = None; }
                            if root.restart_status.as_deref() == Some(WAIT) { root.restart_status = None; }
                            cx.notify();
                        }); }).detach();
                    }
                    cx.notify();
                }).is_err() { break; }
            }
        }).detach();
        Self { open: true, root, host: window.window_handle(), native, visibility, admission, owner, mount,
            session, wake, permit: None, pending_action: None, editor_host: window.window_handle().window_id(), editor: cx.new(|cx| InputState::new(window, cx).placeholder("Folder path")),
            focus: cx.focus_handle(), resize_focus: cx.focus_handle(), prepared_editor: None,
            popout: false, rehosting: false, presentation_error: None, geometry_error: None, roots: Vec::new(), roots_revision: 0, picker: false, picker_attempt: 0, reopening: false,
            report: None, diagnostics_presentation: DiagnosticsPresentation::new(), body_height: DEFAULT_SIZE.height, jump: None,
            scroll: gpui_kit::UniformListScrollHandle::default(), body_scroll: ScrollHandle::new(), message: None }
    }
    pub(super) fn busy(&self) -> bool { self.picker || self.pending_action.is_some() || self.reopening || self.session.view().busy() }
    pub(super) fn host_close_blocked(&self) -> bool {
        self.picker || self.rehosting || self.pending_action.is_some()
    }

    pub(super) fn host_close_blocked_for_transfer(&self) -> bool {
        self.picker || self.pending_action.is_some() || !self.open || self.admission.is_fenced()
    }

    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.popout == popout && self.mount.is_current() && self.host.window_id() == id
    }

    pub(super) fn replace_mount(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, cx: &mut Context<Self>) {
        self.jump = None;
        self.mount = self.owner.attach();
        self.host = host;
        self.native = native;
        self.focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
    }

    pub(super) fn prepare_editor_transfer(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let value = self.editor.read(cx).value();
        let destination = cx.new(|cx| InputState::new(window, cx).placeholder("Folder path").default_value(value));
        let receipt = self.editor.read(cx).preflight_transfer_to(destination.read(cx))
            .map_err(|error| format!("Could not move the folder path input: {error:?}"))?;
        self.prepared_editor = Some((destination, receipt));
        Ok(())
    }

    pub(super) fn commit_editor_transfer(&mut self, cx: &mut Context<Self>) -> Result<(), String> {
        let (destination, receipt) = self.prepared_editor.take()
            .ok_or_else(|| "The folder path input transfer was superseded.".to_owned())?;
        let receipt = self.editor.read(cx).validate_transfer_to(destination.read(cx), receipt)
            .map_err(|error| format!("Could not move the folder path input: {error:?}"))?;
        self.editor.update(cx, |source, cx| {
            destination.update(cx, |target, cx| target.apply_prevalidated_transfer_from(source, receipt, cx))
        }).map_err(|error| format!("Could not move the folder path input: {error:?}"))?;
        self.editor = destination;
        self.editor_host = self.host.window_id();
        Ok(())
    }

    pub(super) fn finish_rehost(&mut self, value: bool) {
        self.rehosting = value;
        if !value {
            self.prepared_editor = None;
        }
    }

    pub(super) fn focus_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_mounted_in(window.window_handle().window_id(), self.popout) {
            if self.rehosting {
                self.focus.focus(window, cx);
            } else {
                self.editor.focus_handle(cx).focus(window, cx);
            }
        }
    }

    pub(super) fn focus_dock_destination(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.focus_host(window, cx);
        self.focus.is_focused(window)
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open && (self.focus.contains_focused(window, cx) || (!self.popout && self.resize_focus.is_focused(window)))
    }

    pub(super) fn shutdown(&mut self) {
        self.jump = None;
        if let Some(pending) = &self.pending_action { pending.lease.store(false, Ordering::Release); }
        self.owner.retire();
        self.picker_attempt = self.picker_attempt.wrapping_add(1);
        self.open = false;
        self.reopening = false;
        self.report = None;
        self.finish_rehost(false);
        self.session.close();
    }

    fn input_owner_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open && !self.rehosting && self.mount.is_current() && !self.admission.is_fenced()
            && self.host.window_id() == window.window_handle().window_id() && window.is_window_active() && !window.has_active_dialog(cx)
            && self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)
                && json_utility::native_host_current(&self.visibility, self.visibility.request_revision.load(Ordering::Acquire), Some(native), self.popout))
            && (self.popout || self.root.upgrade().is_some_and(|root| root.read(cx).external_owner_is_current(window.focused(cx).as_ref(), window, cx)))
    }

    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.pending_action.is_none() && self.input_owner_current(window, cx)
    }

    fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.host_close_blocked_for_transfer() || !self.current(window, cx) { return; }
        if self.editor.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()) {
            self.presentation_error = Some("Finish entering the folder path before changing windows.".to_owned());
            cx.notify();
            return;
        }
        let gesture = self.native.map(|source| hash_dock::Gesture {
            source,
            foreground_authorized: true,
            visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
        });
        let target = !self.popout;
        let source = self.mount.clone();
        let root = self.root.clone();
        self.rehosting = true;
        self.presentation_error = None;
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| root.start_duplicate_finder_rehost(target, gesture, source, cx));
        }).detach();
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker || self.pending_action.is_some() { self.message = Some(WAIT.into()); cx.notify(); return; }
        if !self.current(window, cx) { return; }
        if self.popout {
            let _ = self.root.update(cx, |root, cx| root.drain_duplicate_finder_geometry(cx, true));
            self.shutdown();
            window.remove_window();
            return;
        }
        let owns = self.owns_focus(window, cx);
        let focus = self.focus.clone();
        let resize_focus = self.resize_focus.clone();
        let root = self.root.clone();
        let owner = cx.entity_id();
        let native = self.native;
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        self.shutdown();
        window.defer(cx, move |window, app| { let _ = root.update(app, |root, cx| {
            let retired = root.duplicate_finder_view.as_ref().is_some_and(|view| view.entity_id() == owner && !view.read(cx).open);
            if retired {
                root.floating_workspace.unmount(FLOATING_KEY);
                panel_stack::retire(&mut root.panel_stack, Panel::DuplicateFinderDialog);
            }
            let valid = owns && retired
                && root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                && native.is_some_and(|native| root.native_window == Some(native) && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&root.root_visibility, revision, Some(native), false))
                && window.is_window_active() && !window.has_active_dialog(cx) && root.action_sheet.is_none()
                && root.context_favorite_popup.is_none() && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                && window.focused(cx).is_none_or(|current| focus.contains(&current, window) || current == resize_focus);
            if valid { root.focus_focused_floating_window(window, cx); }
            cx.notify();
        }); });
        cx.notify();
    }
    pub(super) fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>, held: bool) -> bool {
        if !self.owns_focus(window, cx) || !self.input_owner_current(window, cx) { return false; }
        if !held { self.close(window, cx); } true
    }
    fn add(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        match add_root(&mut self.roots, path) {
            Ok(()) => { self.roots_revision = self.roots_revision.wrapping_add(1); self.message = None;
                self.editor.update(cx, |input, cx| input.set_value(String::new(), window, cx)); }
            Err(error) => self.message = Some(error.into()),
        }
        cx.notify();
    }
    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker || !self.current(window, cx) { return; }
        let Some(native) = checked_active_dialog_owner(window).ok().flatten().filter(|owner| Some(*owner) == self.native) else {
            self.message = Some("Activate Duplicate Finder before choosing a folder.".into()); cx.notify(); return;
        };
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        let popout = self.popout;
        if !json_utility::native_host_current(&self.visibility, revision, Some(native), popout) { return; }
        let Some(permit) = self.admission.admit() else { return; };
        self.picker_attempt = self.picker_attempt.wrapping_add(1).max(1); let attempt = self.picker_attempt;
        let roots_revision = self.roots_revision; let editor = self.editor.read(cx).value().to_string();
        let mount = self.mount.clone(); let worker_mount = mount.clone();
        let visibility = self.visibility.clone(); let admission = self.admission.clone();
        let picker = rfd::FileDialog::new().set_parent(&*window);
        self.picker = true; self.message = None;
        let task = cx.background_executor().spawn(async move {
            if !worker_mount.is_current() || admission.is_fenced() || current_foreground_identity() != Some(native.identity)
                || !json_utility::native_host_current(&visibility, revision, Some(native), popout) { return None; }
            Some(picker.pick_folder())
        });
        let weak = cx.entity().downgrade(); let host = self.host;
        cx.spawn(async move |_, cx| {
            let _permit = permit; let selected = task.await.flatten();
            let Some(view) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if view.picker_attempt != attempt { return; }
                view.picker = false;
                if view.message.as_deref() == Some(WAIT) { view.message = None; }
                let current = receipt_current(&mount, attempt, view.picker_attempt, view.open && !view.admission.is_fenced(),
                    view.host.window_id() == window.window_handle().window_id() && view.native == Some(native)
                    && json_utility::native_host_current(&view.visibility, revision, Some(native), popout))
                    && view.roots_revision == roots_revision && view.editor.read(cx).value().as_str() == editor;
                if current && let Some(path) = selected { view.add(path, window, cx); }
                if !view.busy() {
                    let root = view.root.clone();
                    cx.spawn(async move |_, cx| { let _ = root.update(cx, |root, cx| {
                        if root.duplicate_finder_view.as_ref().is_some_and(|view| view.read(cx).busy()) { return; }
                        if root.launcher_search_error.as_deref() == Some(WAIT) { root.launcher_search_error = None; }
                        if root.restart_status.as_deref() == Some(WAIT) { root.restart_status = None; }
                        cx.notify();
                    }); }).detach();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
impl Drop for DuplicateFinderView {
    fn drop(&mut self) {
        if let Some(pending) = &self.pending_action { pending.lease.store(false, Ordering::Release); }
        self.session.close();
        self.wake.close();
    }
}
impl Render for DuplicateFinderView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = self.session.view();
        if self.report.as_ref().is_none_or(|report| !state.matches_report(report)) {
            let report = Arc::new(state.report());
            if self.report.as_ref().is_none_or(|previous| previous.generation() != report.generation()) {
                self.diagnostics_presentation.reset_report();
            }
            self.report = Some(report);
        }
        let report = self.report.as_ref().unwrap().clone();
        let generation = state.generation(); let revision = self.roots_revision;
        let draft = self.editor.read(cx).value().to_string(); let mount = self.mount.clone();
        let picker_attempt = self.picker_attempt;
        let shortcut_mount = mount.clone();
        let report_action_pending = self.pending_action.is_some();
        let (jump, publisher) = self.prepare_jump(cx);
        let layout = body_layout(self.body_height);
        let measure_owner = cx.weak_entity();
        let measure_mount = mount.clone();
        let last_height = self.body_height;
        let measure = gpui::canvas(|_, _, _| (), move |bounds, _, window, app| {
            let height = f32::from(bounds.size.height);
            if height == last_height { return; }
            let owner = measure_owner.clone();
            let mount = measure_mount.clone();
            window.defer(app, move |window, app| {
                let _ = owner.update(app, |view, cx| {
                    if mount.is_current() && mount.matches(&view.mount) && view.body_height != height
                        && view.is_mounted_in(window.window_handle().window_id(), view.popout)
                    {
                        view.body_height = height;
                        cx.notify();
                    }
                });
            });
        }).absolute().inset_0();
        let panel = div().id("duplicate-finder-pane").role(Role::Group).aria_label("Duplicate Finder")
            .key_context("DuplicateFinderPane").track_focus(&self.focus)
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if !window.default_prevented() && shortcut_mount.is_current() && shortcut_mount.matches(&view.mount)
                    && event.keystroke.key == "w" && event.keystroke.modifiers == (Modifiers { control: true, ..Modifiers::default() })
                    && view.owns_focus(window, cx) && view.input_owner_current(window, cx) {
                    if !event.is_held { view.close(window, cx); }
                    window.prevent_default(); cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                if view.owns_focus(window, cx) {
                    let root = view.root.clone();
                    let latched = root.update(cx, |root, _| { let was = root.pane_escape_latched; root.pane_escape_latched = true; was }).unwrap_or(true);
                    if !latched { view.handle_escape(window, cx, false); }
                    cx.stop_propagation();
                }
            })).flex().flex_col().gap_2().size_full().min_h(px(0.0)).min_w(px(0.0)).p_2()
            .child(div().flex().flex_shrink_0().child(
                jump.button(Button::new("dff-presentation").label(if self.popout { "Dock" } else { "Pop Out" })
                    .disabled(self.picker || self.rehosting || report_action_pending)
                    .on_click({ let mount = mount.clone(); cx.listener(move |view, _, window, cx| {
                        if mount.is_current() && mount.matches(&view.mount) { view.request_rehost(window, cx); }
                    }) }), "presentation", if self.popout { "Dock" } else { "Pop Out" }, 0, true, cx),
            ));
        let mut body = div().id("dff-content").flex().flex_col().size_full().min_h(px(0.0))
            .gap_1().overflow_y_scroll().track_scroll(&self.body_scroll)
            .child(Label::new("Choose one or more folders. Duplicate discovery runs only after Start."))
            .child(div().flex().flex_wrap().items_center().gap_1()
                .when(self.editor_host == window.window_handle().window_id(), |bar| bar.child(div().w(px(360.0)).max_w_full()
                    .child(jump.input(Input::new(&self.editor).aria_label("Folder path").disabled(self.picker || self.rehosting || report_action_pending), &self.editor, cx))))
                .child(jump.button(Button::new("dff-choose").label("Choose Folder…").disabled(self.picker || self.rehosting || report_action_pending)
                    .on_click({ let mount = mount.clone(); cx.listener(move |view, _, window, cx| {
                        if mount.is_current() && mount.matches(&view.mount) && view.picker_attempt == picker_attempt { view.choose(window, cx); }
                    }) }), "roots/pick", "Choose a folder", 2, true, cx))
                .child(jump.button(Button::new("dff-add").label("Add Root").disabled(self.picker || self.rehosting || report_action_pending)
                    .on_click({ let mount = mount.clone(); cx.listener(move |view, _, window, cx| {
                        if mount.is_current() && mount.matches(&view.mount) && view.roots_revision == revision && !view.picker
                            && view.editor.read(cx).value().as_str() == draft && view.current(window, cx) {
                            view.add(PathBuf::from(draft.trim()), window, cx);
                        }
                    }) }), "roots/add", "Add this folder root", 3, true, cx)));
        let border = cx.theme().border;
        let start_enabled = !self.picker && !self.rehosting && !report_action_pending && !self.reopening && !state.closed() && !state.busy() && !self.roots.is_empty();
        let footer = div().flex().flex_shrink_0().flex_wrap().gap_1().border_t_1().border_color(border).pt_1().pr_5()
                .child(jump.button(Button::new("dff-start").label("Start Scan").disabled(!start_enabled)
                    .on_click({ let mount = mount.clone(); let roots = self.roots.clone(); cx.listener(move |view, _, window, cx| {
                        if !mount.is_current() || !mount.matches(&view.mount) || view.picker || view.reopening || view.session.view().closed() || view.roots_revision != revision
                            || view.roots != roots || view.session.view().generation() != generation || view.session.view().busy() || !view.current(window, cx) { return; }
                        let Some(permit) = view.admission.admit() else { return; };
                        match view.session.start(roots.clone()) {
                            Ok(_) => { view.permit = Some(permit); view.message = None; }
                            Err(error) => view.message = Some(format!("Could not start scan: {error}")),
                        }
                        cx.notify();
                    }) }), "scan/start", "Start duplicate scan", u64::MAX - 2, start_enabled, cx))
                .child(jump.button(Button::new("dff-cancel").label("Cancel Scan").disabled(self.rehosting || report_action_pending || !state.busy())
                    .on_click({ let mount = mount.clone(); cx.listener(move |view, _, window, cx| {
                        if mount.is_current() && mount.matches(&view.mount) && view.session.view().generation() == generation
                            && view.current(window, cx) { let _ = view.session.cancel(); cx.notify(); }
                    }) }), "scan/cancel", "Cancel duplicate scan", u64::MAX - 1, state.busy(), cx))
                .child(jump.button(Button::new("dff-close").label("Close").disabled(self.rehosting || report_action_pending).on_click({ let mount = mount.clone(); cx.listener(move |view, _, window, cx| {
                    if mount.is_current() && mount.matches(&view.mount) { view.close(window, cx); }
                }) }), "dialog/close", "Close Duplicate Finder", u64::MAX, true, cx));
        for message in [&self.message, &self.presentation_error, &self.geometry_error].into_iter().flatten() {
            body = body.child(Label::new(message.clone()));
        }
        if self.roots.is_empty() { body = body.child(Label::new("No roots selected.")); }
        let mut root_list = div().id("dff-roots").flex().flex_col().flex_shrink_0()
            .max_h(px(120.0)).overflow_y_scroll();
        for (index, path) in self.roots.iter().enumerate() {
            let path = path.clone(); let issued = mount.clone();
            root_list = root_list.child(div().flex().gap_2().child(Label::new(path.display().to_string()).id(SharedString::from(format!("dff-root-label-{index}"))))
                .child(jump.button(Button::new(SharedString::from(format!("dff-remove-{index}"))).label("Remove").disabled(self.rehosting || self.picker || report_action_pending)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if issued.is_current() && issued.matches(&view.mount) && view.roots_revision == revision
                            && view.roots.get(index) == Some(&path) && !view.picker && view.current(window, cx) {
                            view.roots.remove(index); view.roots_revision = view.roots_revision.wrapping_add(1); view.message = None; cx.notify();
                        }
                    })), &format!("roots/remove/{index}"), &format!("Remove root {}", index + 1), 4 + index as u64, true, cx)));
        }
        body = body.child(root_list).child(div().border_t_1().border_color(border));
        let status = if self.reopening {
            "Waiting for the previous scan to retire…".to_owned()
        } else {
            scan_summary(state.status(), state.busy(), report.totals())
        };
        body = body.child(Label::new(status).whitespace_normal());
        if state.status() == DuplicateFinderStatus::Scanning && let Some(progress) = state.progress() {
            body = body.child(Label::new(format!("{} · roots {}/{} · {} directories · {} files",
                progress.stage, progress.roots_completed, progress.roots_total, progress.directories_scanned, progress.files_seen)));
            if let (Some(done), Some(total), Some(bytes)) = (progress.files_completed, progress.files_total, progress.bytes_processed) {
                body = body.child(Label::new(format!("Content verification · {done}/{total} files · {bytes} bytes read")));
            }
        }
        let counts = report.counts();
        if counts.files_seen + counts.directories_scanned + counts.inaccessible + counts.reparse_excluded + counts.cloud_excluded != 0 {
            body = body.child(Label::new(format!("{} files · {} directories scanned · {} inaccessible · {} excluded",
                counts.files_seen, counts.directories_scanned, counts.inaccessible, counts.reparse_excluded + counts.cloud_excluded)));
        }
        if state.status() != DuplicateFinderStatus::Scanning {
            let mut roots = div().id("dff-report-roots").flex().flex_col().flex_shrink_0()
                .max_h(px(layout.roots)).overflow_y_scroll();
            for (index, (path, status, counts)) in report.root_summaries().enumerate() {
                roots = roots.child(Label::new(root_summary(path, &status, counts)).whitespace_normal()
                    .id(SharedString::from(format!("dff-report-root-{index}"))));
            }
            body = body.child(roots);
        }
        let diagnostics_count = report.diagnostics().count();
        if let Some(heading) = diagnostics_heading(diagnostics_count, report.diagnostics_truncated()) {
            let popout = self.popout;
            let expanded = self.diagnostics_presentation.expanded(popout);
            let disclosure = Button::new("dff-diagnostics-disclosure")
                .small()
                .text()
                .w_full()
                .h(px(20.0))
                .accessibility_label(format!("{} · {} diagnostics", heading, if expanded { "Collapse" } else { "Expand" }))
                .on_click({
                    let mount = mount.clone();
                    cx.listener(move |view, _, window, cx| {
                        if !mount.is_current() || !mount.matches(&view.mount) || view.popout != popout
                            || view.session.view().generation() != generation || !view.current(window, cx) {
                            return;
                        }
                        view.diagnostics_presentation.toggle(popout);
                        cx.notify();
                    })
                })
                .child(div().flex().w_full().min_w_0().items_center().gap(px(1.0))
                    .child(Icon::new(if expanded { IconName::ChevronDown } else { IconName::ChevronRight }).size_2())
                    .child(Label::new(heading)));
            body = body.child(disclosure);
            if expanded {
                let mut diagnostics = div().id("dff-diagnostics").flex().flex_col().flex_shrink_0()
                    .max_h(px(layout.diagnostics)).overflow_y_scroll().track_scroll(self.diagnostics_presentation.scroll(popout));
                for (index, (path, message)) in report.diagnostics().take(64).enumerate() {
                    diagnostics = diagnostics.child(Label::new(path.map_or_else(|| message.to_owned(), |path| format!("{} · {message}", path.display())))
                        .id(SharedString::from(format!("dff-diagnostic-{index}"))));
                }
                if report.diagnostics_truncated() {
                    diagnostics = diagnostics.child(Label::new("Additional diagnostics were omitted by the scan limit.")
                        .id("dff-diagnostics-truncated"));
                }
                body = body.child(diagnostics);
            }
        }
        if report.truncated() { body = body.child(Label::new("The visible result list reached its display limit; scan totals remain unchanged.")); }
        if report.len() != 0 {
            use actions::ResultAction;
            let row_report = report.clone();
            let action_basis = actions::RowActionBasis::new(self, report.clone(), cx);
            let list = gpui_kit::uniform_list("dff-results", report.len(), move |range, _, app| {
                range.filter_map(|index| {
                    let row = row_report.row(index)?;
                    let group_copy = matches!(&row, DuplicateFinderRow::VerifiedGroup { .. });
                    let member_actions = matches!(&row, DuplicateFinderRow::VerifiedFile { .. } | DuplicateFinderRow::UnverifiedKnownFile { .. });
                    let member_available = member_actions && row_report.file_action_target(index).is_ok();
                    let (text, detail) = match row {
                        DuplicateFinderRow::VerifiedGroup { bytes, files, duplicate_bytes } => (
                            format!("Verified duplicate group · {bytes} bytes each · {files} distinct files"),
                            Some(format!("{duplicate_bytes} logical duplicate bytes")),
                        ),
                        DuplicateFinderRow::VerifiedFile { path, bytes } => (path.display().to_string(), Some(format!("{bytes} bytes"))),
                        DuplicateFinderRow::UnverifiedGroup { bytes } => (
                            format!("Content match with unverified identity · {bytes} bytes each"),
                            Some("Excluded from verified totals".to_owned()),
                        ),
                        DuplicateFinderRow::UnverifiedKnownFile { path, bytes } => (
                            path.display().to_string(), Some(format!("{bytes} bytes · identity-unverified match")),
                        ),
                        DuplicateFinderRow::UnverifiedPath { path, bytes } => (
                            path.display().to_string(), Some(format!("{bytes} bytes · identity unavailable")),
                        ),
                    };
                    let order = 4 + MAX_ROOTS as u64 + index as u64 * 2;
                    Some(div().id(SharedString::from(format!("dff-result-{index}")))
                        .h(px(56.0)).w_full().flex().flex_col().justify_center().px_1()
                        .child(div().id(SharedString::from(format!("dff-result-path-{index}")))
                            .min_w_0().w_full().overflow_x_scrollbar()
                            .child(Label::new(text).id(SharedString::from(format!("dff-result-label-{index}")))
                                .whitespace_nowrap().flex_shrink_0()))
                        .child(div().flex().items_center().gap_1().w_full()
                            .when_some(detail, |row, detail| row.child(
                                div().id(SharedString::from(format!("dff-result-detail-scroll-{index}")))
                                    .flex_1().min_w_0().overflow_x_scrollbar()
                                    .child(Label::new(detail).id(SharedString::from(format!("dff-result-detail-{index}")))
                                        .whitespace_nowrap().flex_shrink_0())))
                            .when(group_copy, |row| row.child(jump.button(
                                action_basis.button(index, ResultAction::CopyPaths, true), &format!("copy/{index}"),
                                "Copy paths for this verified group", order, true, app)))
                            .when(member_actions, |row| row
                                .child(jump.button(action_basis.button(index, ResultAction::Open, member_available),
                                    &format!("open/{index}"), "Open this verified path", order, member_available, app))
                                .child(jump.button(action_basis.button(index, ResultAction::Reveal, member_available),
                                    &format!("reveal/{index}"), "Reveal this verified path", order + 1, member_available, app))))
                        .into_any_element())
                }).collect::<Vec<_>>()
            }).track_scroll(&self.scroll).h(px(layout.results)).w_full();
            body = body.child(div().flex_shrink_0().border_t_1().border_color(border).pt_2().child(list));
        }
        panel.child(div().relative().flex_1().min_h_0().min_w_0().child(body).child(measure))
            .child(footer).children(publisher)
    }
}

impl RootWindow {
    pub(super) fn open_duplicate_finder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced() || window.has_active_dialog(cx) || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)) { return; }
        if self.duplicate_finder_popup.is_some() {
            self.reveal_duplicate_finder_popup(window, cx);
            return;
        }
        if self.duplicate_finder_retiring.iter().any(|window| window.native_window.is_none_or(native_window_is_valid)) {
            self.launcher_search_error = Some(WAIT.into());
            cx.notify();
            return;
        }
        let view = if let Some(existing) = &self.duplicate_finder_view {
            let existing = existing.clone();
            if existing.read(cx).rehosting { return; }
            if existing.read(cx).open {
                self.raise_duplicate_finder_workspace(window, cx);
                cx.notify();
                return;
            }
            let reopened = existing.update(cx, |view, _| view.session.reopen());
            if let Err(error) = &reopened && !matches!(error, DuplicateFinderSessionError::WorkerRetiring) {
                self.launcher_search_error = Some(format!("Could not reopen Duplicate Finder: {error}"));
                cx.notify();
                return;
            }
            existing.update(cx, |view, cx| {
                let host = window.window_handle();
                if view.editor_host != host.window_id() {
                    view.editor = {
                        let value = view.editor.read(cx).value();
                        cx.new(|cx| InputState::new(window, cx).placeholder("Folder path").default_value(value))
                    };
                    view.editor_host = host.window_id();
                }
                view.replace_mount(host, self.native_window, cx);
                view.open = true;
                view.popout = false;
                view.reopening = matches!(reopened, Err(DuplicateFinderSessionError::WorkerRetiring));
            });
            existing
        } else {
            let root = cx.entity().downgrade();
            let native = self.native_window;
            let visibility = self.root_visibility.clone();
            let admission = self.restart_admission.clone();
            let activity = self.activity_center.clone();
            let view = cx.new(|cx| DuplicateFinderView::new(window, cx, root, native, visibility, admission, activity));
            self.duplicate_finder_view = Some(view.clone());
            view
        };
        self.query_history.reset();
        self.raise_duplicate_finder_workspace(window, cx);
        let key = multi_launcher::settings::UtilityToolKey::parse("duplicate-finder").ok();
        if key.and_then(|key| self.utility_presentations.preference(key)) == Some(multi_launcher::settings::RememberedPresentation::Popout)
            && let Some(native) = self.native_window
        {
            let (mount, focus) = view.update(cx, |view, cx| {
                view.rehosting = true;
                view.focus.focus(window, cx);
                (view.mount.clone(), view.focus.clone())
            });
            let origin = ColdUtilityOrigin {
                host: window.window_handle(),
                native,
                focus,
                revision: self.root_visibility.request_revision.load(Ordering::Acquire),
            };
            let root = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                let _ = root.update(cx, |root, cx| root.start_duplicate_finder_cold_rehost(mount, origin, cx));
            }).detach();
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{add_root, current_provider, diagnostics_heading, receipt_current, DiagnosticsPresentation, root_status_label};
    use multi_launcher::plugin::Plugin;
    #[test]
    fn duplicate_body_scales_result_viewport_and_caps_status_lists() {
        let compact = super::body_layout(200.);
        assert_eq!((compact.results, compact.roots, compact.diagnostics), (80., 32., 44.));
        let tall = super::body_layout(1200.);
        assert_eq!((tall.results, tall.roots, tall.diagnostics), (480., 72., 96.));
        let collapsed = super::body_layout(-1.);
        assert_eq!((collapsed.results, collapsed.roots, collapsed.diagnostics), (0., 0., 0.));
    }
    #[test]
    fn diagnostics_heading_counts_omitted_diagnostics_and_hides_empty_sections() {
        assert_eq!(diagnostics_heading(0, false), None);
        assert_eq!(diagnostics_heading(0, true), None);
        assert_eq!(diagnostics_heading(1, false).as_deref(), Some("Diagnostics (1)"));
        assert_eq!(diagnostics_heading(64, true).as_deref(), Some("Diagnostics (65)"));
    }
    #[test]
    fn diagnostics_disclosure_matches_host_scoped_stock_state_and_resets_for_new_report() {
        let mut presentation = DiagnosticsPresentation::new();
        assert!(!presentation.expanded(false));
        assert!(!presentation.expanded(true));
        presentation.toggle(false);
        assert!(presentation.expanded(false));
        assert!(!presentation.expanded(true));
        presentation.toggle(true);
        assert!(presentation.expanded(true));

        presentation.reset_report();
        assert!(!presentation.expanded(false));
        assert!(!presentation.expanded(true));
    }
    #[test]
    fn duplicate_scan_summary_distinguishes_draining_retired_and_unverified() {
        use super::{DuplicateFinderStatus::*, DuplicateFinderTotals, scan_summary};
        let empty = DuplicateFinderTotals::default();
        assert!(scan_summary(Cancelled, true, empty).contains("still draining"));
        assert!(scan_summary(Cancelled, false, empty).contains("Start a new scan"));
        assert!(scan_summary(Complete, false, empty).contains("No byte-identical groups"));
        assert!(!scan_summary(Partial, false, empty).contains("No byte-identical groups"));
        let matches = DuplicateFinderTotals { identity_unverified_matches: 2, ..empty };
        let summary = scan_summary(Complete, false, matches);
        assert!(summary.contains("2 identity-unverified matches"));
        assert!(!summary.contains("No byte-identical groups"));
        assert!(!scan_summary(Cancelled, true, matches).contains("verified groups"));
    }

    #[test]
    fn duplicate_root_summary_omits_empty_exclusions() {
        use super::{DuplicateFinderCounts, root_summary};
        let path = std::path::Path::new("folder");
        assert_eq!(root_summary(path, "Complete", Default::default()), "folder · complete");
        let counts = DuplicateFinderCounts {
            inaccessible: 1, reparse_excluded: 2, cloud_excluded: 3, ..Default::default()
        };
        assert_eq!(root_summary(path, "Partial", counts),
            "folder · partial · 1 inaccessible · 2 reparse excluded · 3 cloud placeholders excluded");
    }

    #[test]
    fn report_root_status_labels_match_the_stock_text() {
        assert_eq!(root_status_label("SkippedOverlap"), "skipped overlapping root");
        assert_eq!(root_status_label("UnsupportedIdentity"), "unsupported identity");
        assert_eq!(root_status_label("FutureStatus"), "FutureStatus");
    }
    #[test]
    fn root_draft_limits_and_current_picker_receipt() {
        let mut roots = Vec::new();
        assert!(add_root(&mut roots, "owned".into()).is_ok());
        assert!(add_root(&mut roots, "owned".into()).is_err());
        assert_eq!(roots.len(), 1);
        let owner = super::super::utility_mount::MountOwner::default(); let mount = owner.attach();
        assert!(receipt_current(&mount, 2, 2, true, true));
        assert!(!receipt_current(&mount, 2, 3, true, true));
        owner.retire(); assert!(!receipt_current(&mount, 2, 2, true, true));
    }
    #[test]
    fn exact_provider_rejects_forged_or_disabled_actions() {
        let row = multi_launcher::plugins::duplicate_finder::DuplicateFinderPlugin.search("dff").pop().unwrap();
        assert!(current_provider("DFF", &row, None, None));
        assert!(!current_provider("dff extra", &row, None, None));
        let mut forged = row.clone(); forged.args = Some("path".into());
        assert!(!current_provider("dff", &forged, None, None));
        assert!(!current_provider("dff", &row, Some(&std::collections::HashSet::new()), None));
    }
}
