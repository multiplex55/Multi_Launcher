//! Retained Folder Size scanner backed by the shared session.
mod report;
mod jump;
mod floating;
pub(super) use floating::{DEFAULT_SIZE, KEY as FLOATING_KEY, MAX_SIZE, MIN_SIZE, render_current_frame};
mod actions;
use super::*;
use multi_launcher::batch_rename::ExplicitDirectoryRoot;
use multi_launcher::folder_size::{FolderSizeSession, FolderSizeSessionStatus};
use multi_launcher::plugin::Plugin;

pub(super) const WAIT: &str = "Wait for the Folder Size operation to finish.";

use super::file_search_handoff::{FileSearchOrigin, HandoffTarget};

pub(super) fn current_provider(query: &str, action: &Action, enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>) -> bool {
    enabled.is_none_or(|set| set.contains("folder_size"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "folder_size")
        && action.args.is_none() && matches!(parse_action(action), Ok(Command::Dialog(DialogCommand::FolderSize)))
        && super::search_providers::search_routed(
            [&multi_launcher::plugins::folder_size::FolderSizePlugin as &dyn Plugin], query, enabled, capabilities)
            .into_iter().any(|(name, row)| name == "folder_size" && row == *action)
}

fn picker_current(mount: &utility_mount::MountReceipt, attempt: u64, current: u64, open: bool, host: bool) -> bool {
    mount.is_current() && attempt == current && open && host
}

#[derive(Clone, PartialEq, Eq)]
struct ScanDraft { root: ExplicitDirectoryRoot, recursive: bool }
impl ScanDraft {
    fn freeze(root: Option<&ExplicitDirectoryRoot>, recursive: bool) -> Option<Self> {
        Some(Self { root: root?.clone(), recursive })
    }
}

fn scan_receipt_current(issued: &ScanDraft, current: Option<&ScanDraft>, issued_generation: u64, generation: u64) -> bool {
    current == Some(issued) && issued_generation == generation
}

fn session_status_label(status: FolderSizeSessionStatus) -> &'static str {
    match status {
        FolderSizeSessionStatus::Idle => "Ready",
        FolderSizeSessionStatus::Scanning => "Scanning…",
        FolderSizeSessionStatus::RefreshQueued => "Refresh queued; current native call is settling…",
        FolderSizeSessionStatus::Cancelled => "Cancelled — last verified subtotal is frozen.",
        FolderSizeSessionStatus::Complete => "Complete",
        FolderSizeSessionStatus::Partial => "Partial — some entries could not be measured.",
        FolderSizeSessionStatus::Failed => "Failed — no complete result was produced.",
        FolderSizeSessionStatus::Closed => "Session closed",
    }
}

fn rehost_allowed(open: bool, rehosting: bool, picker: bool, fenced: bool, popout: bool, target: bool, mount: &utility_mount::MountReceipt) -> bool {
    open && !rehosting && !picker && !fenced && popout != target && mount.is_current()
}
fn prefill_changes_root(current: Option<&ExplicitDirectoryRoot>, incoming: &ExplicitDirectoryRoot) -> bool {
    current != Some(incoming)
}
fn inherited_prefers_popout(source_popout: bool, fresh: bool, remembered_popout: bool) -> bool {
    source_popout || (fresh && remembered_popout)
}
#[derive(Debug, PartialEq, Eq)]
enum EscapeDisposition { Hold, DismissMenu, Close }
fn escape_disposition(menu_open: bool, held: bool) -> EscapeDisposition {
    if held { EscapeDisposition::Hold }
    else if menu_open { EscapeDisposition::DismissMenu }
    else { EscapeDisposition::Close }
}

pub(super) struct FolderSizeView {
    pub(super) open: bool,
    pub(super) root: WeakEntity<RootWindow>,
    host: AnyWindowHandle,
    pub(super) native: Option<NativeWindow>,
    visibility: RootVisibility,
    pub(super) admission: Arc<RestartAdmission>,
    pub(super) owner: utility_mount::MountOwner,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    pub(super) staging: bool,
    pub(super) presentation_error: Option<String>,
    pub(super) geometry_error: Option<String>,
    pub(super) mount: utility_mount::MountReceipt,
    session: FolderSizeSession,
    wake: Arc<HashWakeSignal>,
    root_choice: Option<ExplicitDirectoryRoot>,
    report_root: Option<ExplicitDirectoryRoot>,
    report_ui: report::ReportUi,
    report_recursive: bool,
    recursive: bool,
    pub(super) picker: bool,
    jump: Option<std::rc::Rc<std::cell::RefCell<jump::Panel>>>,
    paint: jump::Paint,
    recursive_focus: FocusHandle,
    picker_attempt: u64,
    scan_permit: Option<EffectPermit>,
    effect_lease: Option<Arc<AtomicBool>>,
    effect_pending: bool,
    effect_focus_guard: Option<Subscription>,
    effect_activation_guard: Option<Subscription>,
    copy_focus: FocusHandle,
    reveal_focus: FocusHandle,
    action_anchor: FocusHandle,
    table_focus: FocusHandle,
    menu_focus: FocusHandle,
    menu_focus_guard: Option<Subscription>,
    menu_escape_waiting: bool,
    menu_close_waiting: bool,
    menu_activation_guard: Option<Subscription>,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    pub(super) choose_focus: FocusHandle,
    message: Option<String>,
}

impl FolderSizeView {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>, root: WeakEntity<RootWindow>,
        native: Option<NativeWindow>, visibility: RootVisibility, admission: Arc<RestartAdmission>,
        activity: multi_launcher::activity::ActivityCenter) -> Self {
        let wake = Arc::new(HashWakeSignal::default());
        let signal = wake.clone();
        let session = FolderSizeSession::new_with_activity_center(move || signal.notify(), activity);
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let menu_activation_guard = cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.menu_escape_waiting = false; view.menu_close_waiting = false;
                if view.report_ui.menu.is_some() { view.dismiss_report_menu(); cx.notify(); }
            }
        });
        let weak = cx.entity().downgrade();
        let receiver = wake.clone();
        cx.spawn(async move |_, cx| {
            while receiver.wait().await {
                if weak.update(cx, |view, cx| {
                    view.sync_report();
                    if !view.session.view().is_busy() { view.scan_permit = None; }
                    cx.notify();
                }).is_err() { break; }
            }
        }).detach();
        Self { open: true, root, host: window.window_handle(), native, visibility, admission, owner, mount,
            popout: false, rehosting: false, staging: false, presentation_error: None, geometry_error: None,
            jump: None, paint: jump::Paint::default(), recursive_focus: cx.focus_handle(),
            session, wake, root_choice: None, report_root: None, report_ui: report::ReportUi::default(), report_recursive: true, recursive: true, picker: false, picker_attempt: 0,
            scan_permit: None, effect_lease: None, effect_pending: false, effect_focus_guard: None, effect_activation_guard: None,
            copy_focus: cx.focus_handle(), reveal_focus: cx.focus_handle(), action_anchor: cx.focus_handle(),
            table_focus: cx.focus_handle(),
            menu_focus: cx.focus_handle(), menu_focus_guard: None, menu_escape_waiting: false,
            menu_close_waiting: false, menu_activation_guard: Some(menu_activation_guard),
            focus: cx.focus_handle(), resize_focus: cx.focus_handle(), choose_focus: cx.focus_handle(), message: None }
    }
    pub(super) fn host_close_blocked(&self) -> bool { self.picker || self.rehosting || self.effect_pending }
    pub(super) fn busy(&self) -> bool { self.picker || self.effect_pending || self.session.view().is_busy() }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open && (self.focus.contains_focused(window, cx) || (!self.popout && self.resize_focus.is_focused(window)))
    }
    pub(super) fn shutdown(&mut self) {
        if let Some(lease) = &self.effect_lease { lease.store(false, Ordering::Release); }
        self.owner.retire(); self.picker_attempt = self.picker_attempt.wrapping_add(1);
        self.open = false; self.rehosting = false; self.staging = false; self.session.close();
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker || self.effect_pending { self.message = Some(WAIT.into()); cx.notify(); return; }
        if !self.open || !self.mount.is_current() || self.host.window_id() != window.window_handle().window_id() { return; }
        if self.rehosting { return; }
        if self.popout { let _ = self.root.update(cx, |root, cx| root.drain_folder_size_geometry(cx, true)); self.shutdown(); window.remove_window(); return; }
        let owns = self.owns_focus(window, cx); let retired_focus = self.focus.clone();
        let retired_resize_focus = self.resize_focus.clone();
        let root = self.root.clone(); let owner = cx.entity_id(); let native = self.native;
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        self.shutdown();
        window.defer(cx, move |window, app| { let _ = root.update(app, |root, cx| {
            let retired = root.folder_size_view.as_ref().is_some_and(|view| view.entity_id() == owner && !view.read(cx).open);
            if retired {
                root.floating_workspace.unmount(FLOATING_KEY);
                panel_stack::retire(&mut root.panel_stack, Panel::FolderSizeDialog);
            }
            let current = owns && retired
                && root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                && native.is_some_and(|native| root.native_window == Some(native)
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(&root.root_visibility, revision, Some(native), false))
                && window.is_window_active() && !window.has_active_dialog(cx)
                && root.action_sheet.is_none() && root.context_favorite_popup.is_none()
                && !context_stack_has_primary(&window.context_stack(), "PopupMenu")
                && window.focused(cx).is_none_or(|focus| retired_focus.contains(&focus, window) || focus == retired_resize_focus);
            if current { root.focus_focused_floating_window(window, cx); }
            cx.notify();
        }); });
        cx.notify();
    }
    pub(super) fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>, held: bool) -> bool {
        if !self.owns_focus(window, cx) || !self.gesture_current(window, cx) { return false; }
        match escape_disposition(self.report_ui.menu.is_some(), held) {
            EscapeDisposition::Hold => {}
            EscapeDisposition::DismissMenu => { self.dismiss_report_menu(); self.action_anchor.focus(window, cx); cx.notify(); }
            EscapeDisposition::Close => self.close(window, cx),
        }
        true
    }
    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open && (!self.staging || popout) && self.popout == popout && self.mount.is_current() && self.host.window_id() == id
    }
    pub(super) fn replace_mount(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        self.mount = self.owner.attach(); self.host = host; self.native = native;
        self.jump = None; self.paint = jump::Paint::default(); self.recursive_focus = cx.focus_handle();
        self.focus = cx.focus_handle(); self.resize_focus = cx.focus_handle(); self.choose_focus = cx.focus_handle(); self.report_ui.reset_host();
        self.copy_focus = cx.focus_handle(); self.reveal_focus = cx.focus_handle(); self.action_anchor = cx.focus_handle();
        self.table_focus = cx.focus_handle();
        self.menu_focus = cx.focus_handle(); self.menu_focus_guard = None; self.menu_escape_waiting = false; self.menu_close_waiting = false;
        self.menu_activation_guard = Some(cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.menu_escape_waiting = false; view.menu_close_waiting = false;
                if view.report_ui.menu.is_some() { view.dismiss_report_menu(); cx.notify(); }
            }
        }));
    }
    pub(super) fn focus_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_mounted_in(window.window_handle().window_id(), self.popout) { self.choose_focus.focus(window, cx); }
    }
    pub(super) fn prefill(&mut self, root: ExplicitDirectoryRoot, cx: &mut Context<Self>) {
        if prefill_changes_root(self.root_choice.as_ref(), &root) {
            let _ = self.session.cancel();
            self.root_choice = Some(root);
            self.report_root = None;
            self.sync_report();
        }
        self.message = None;
        cx.notify();
    }
    pub(super) fn request_rehost(&mut self, target: bool, cx: &mut Context<Self>) {
        if self.effect_pending || !rehost_allowed(self.open, self.rehosting, self.picker, self.admission.is_fenced(), self.popout, target, &self.mount) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let revision = root.read(cx).root_visibility.request_revision.load(Ordering::Acquire);
        let gesture = self.native.map(|source| hash_dock::Gesture { source, foreground_authorized: native_window_is_valid(source) && current_foreground_identity() == Some(source.identity), visibility_revision: revision });
        self.rehosting = true; let mount = self.mount.clone(); let root = self.root.clone();
        cx.spawn(async move |_, cx| { let _ = root.update(cx, |root, cx| root.start_folder_size_rehost(target, gesture, mount, cx)); }).detach(); cx.notify();
    }
    fn gesture_current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open && !self.rehosting && !self.effect_pending && self.mount.is_current() && !self.admission.is_fenced() && self.host.window_id() == window.window_handle().window_id()
            && window.is_window_active() && !window.has_active_dialog(cx)
            && self.native.is_some_and(|native| current_foreground_identity() == Some(native.identity)
                && (json_utility::native_host_current(&self.visibility, self.visibility.request_revision.load(Ordering::Acquire), Some(native), self.popout)))
            && (self.popout || self.root.upgrade().is_some_and(|root| root.read(cx).external_owner_is_current(window.focused(cx).as_ref(), window, cx)))
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker || !self.gesture_current(window, cx) { return; }
        let Some(owner) = checked_active_dialog_owner(window).ok().flatten().filter(|owner| Some(*owner) == self.native) else {
            self.message = Some("Activate the launcher before choosing a folder.".into()); cx.notify(); return;
        };
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        if !self.popout && !json_utility::native_host_current(&self.visibility, revision, Some(owner), false) { return; }
        let popup = self.popout;
        let Some(permit) = self.admission.admit() else { return; };
        self.picker_attempt = self.picker_attempt.wrapping_add(1).max(1);
        let attempt = self.picker_attempt; let mount = self.mount.clone(); let worker_mount = mount.clone();
        let visibility = self.visibility.clone(); let admission = self.admission.clone();
        self.picker = true; self.message = None;
        let picker = rfd::FileDialog::new().set_parent(&*window);
        let task = cx.background_executor().spawn(async move {
            if !worker_mount.is_current() || admission.is_fenced() || current_foreground_identity() != Some(owner.identity)
                || !json_utility::native_host_current(&visibility, revision, Some(owner), popup) { return None; }
            Some(picker.pick_folder())
        });
        let weak = cx.entity().downgrade(); let host = self.host;
        cx.spawn(async move |_, cx| {
            let _permit = permit; let selected = task.await.flatten();
            let Some(view) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if view.picker_attempt != attempt { return; }
                view.picker = false;
                let current = picker_current(&mount, attempt, view.picker_attempt, view.open && !view.admission.is_fenced(),
                    view.host.window_id() == window.window_handle().window_id() && view.native == Some(owner)
                    && view.popout == popup && json_utility::native_host_current(&view.visibility, revision, Some(owner), popup));
                if current { if let Some(path) = selected {
                    match ExplicitDirectoryRoot::new(path) {
                        Ok(root) => {
                            if view.root_choice.as_ref().map(|old| old.as_path()) != Some(root.as_path()) {
                                let _ = view.session.cancel(); view.report_root = None; view.sync_report();
                            }
                            view.root_choice = Some(root); view.message = None;
                        }
                        Err(error) => view.message = Some(format!("Cannot use this folder: {error:?}")),
                    }
                }}
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn scan(&mut self, draft: ScanDraft, generation: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.picker || !self.gesture_current(window, cx)
            || !scan_receipt_current(&draft, ScanDraft::freeze(self.root_choice.as_ref(), self.recursive).as_ref(),
                generation, self.session.view().generation()) { return; }
        let permit = if self.scan_permit.is_none() { self.admission.admit() } else { None };
        if self.scan_permit.is_none() && permit.is_none() { return; }
        self.report_root = Some(draft.root.clone()); self.report_recursive = draft.recursive;
        match self.session.refresh(draft.root, draft.recursive) {
            Ok(_) => { if self.scan_permit.is_none() { self.scan_permit = permit; } self.message = None; }
            Err(error) => { self.report_root = None; self.message = Some(format!("Could not start scan: {error}")); }
        }
        self.sync_report();
        cx.notify();
    }
    fn sync_report(&mut self) {
        self.report_ui.report.sync(&self.session.view(), self.report_root.as_ref(), self.root_choice.as_ref());
        self.report_ui.report.sync_visible_rows();
    }
}
impl Drop for FolderSizeView { fn drop(&mut self) { self.session.close(); self.wake.close(); } }

impl Render for FolderSizeView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_report();
        let snapshot = self.session.view();
        let (paint, publisher) = self.prepare_jump(cx);
        self.paint = paint;
        let show_report = self.root_choice.as_ref().is_some_and(|root| self.report_root.as_ref() == Some(root));
        let shortcut_mount = self.mount.clone();
        let mut panel = div().id("folder-size-pane").key_context("FolderSizePane").track_focus(&self.focus)
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.is_held { view.menu_escape_waiting = false; }
                if event.keystroke.key == "w" && !event.is_held { view.menu_close_waiting = false; }
                if !window.default_prevented() && shortcut_mount.is_current() && shortcut_mount.matches(&view.mount)
                    && event.keystroke.key == "w"
                    && event.keystroke.modifiers == (Modifiers { control: true, ..Modifiers::default() })
                    && view.owns_focus(window, cx) && view.gesture_current(window, cx) {
                    if view.menu_close_waiting { cx.stop_propagation(); return; }
                    if !event.is_held {
                        if view.report_ui.menu.is_some() {
                            view.dismiss_report_menu(); view.menu_close_waiting = true;
                            view.action_anchor.focus(window, cx); cx.notify();
                        } else { view.close(window, cx); }
                    }
                    cx.stop_propagation();
                }
            }))
            .capture_action(cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                if view.owns_focus(window, cx) && view.popout {
                    if !view.menu_escape_waiting {
                        let had_menu = view.report_ui.menu.is_some();
                        view.handle_escape(window, cx, false);
                        if had_menu { view.menu_escape_waiting = true; }
                    }
                    cx.stop_propagation();
                } else if view.owns_focus(window, cx) {
                    let root = view.root.clone();
                    let latched = root.update(cx, |root, _| { let was = root.pane_escape_latched; root.pane_escape_latched = true; was }).unwrap_or(true);
                    if !latched { view.handle_escape(window, cx, false); }
                    cx.stop_propagation();
                }
            }))
            .capture_key_up(cx.listener(|view, event: &gpui_kit::KeyUpEvent, _, _| {
                if event.keystroke.key == "escape" { view.menu_escape_waiting = false; }
                if event.keystroke.key == "w" { view.menu_close_waiting = false; }
            })).flex().flex_col().gap_2().w_full().p_3()
            .when(self.popout, |panel| panel.child(Label::new("Folder Size")))
            .child(div().id("folder-size-action-anchor").track_focus(&self.action_anchor));
        let weak = cx.entity().downgrade(); let mount = self.mount.clone();
        let recursive = self.recursive; let generation = snapshot.generation(); let draft = ScanDraft::freeze(self.root_choice.as_ref(), recursive);
        let picker_attempt = self.picker_attempt;
        let recursive_toggle = Checkbox::new("folder-size-recursive").accessibility_label("Include subfolders").checked(self.recursive)
            .disabled(self.picker).on_change(move |state, _, window, app| {
                let _ = weak.update(app, |view, cx| { if mount.is_current() && mount.matches(&view.mount) && !view.picker && view.recursive == recursive
                    && view.session.view().generation() == generation && view.gesture_current(window, cx) { view.recursive = state == CheckboxState::Checked; cx.notify(); } });
            }).child(div().flex().items_center().gap_2()
                .child(appearance::checkbox_indicator(self.recursive, cx)).child(Label::new("Include subfolders")));
        if let Some(error) = self.presentation_error.as_ref().or(self.geometry_error.as_ref()) { panel = panel.child(Label::new(error.clone())); }
        let target = !self.popout; let rehost_mount = self.mount.clone();
        panel = panel.child(div().flex().child(self.paint.button(Button::new("folder-size-rehost").label(if self.popout { "Dock" } else { "Pop Out" }).disabled(self.picker || self.rehosting || self.effect_pending).on_click(cx.listener(move |view, _, window, cx| {
            if rehost_mount.is_current() && rehost_mount.matches(&view.mount) && view.gesture_current(window, cx) { view.request_rehost(target, cx); }
        })), "rehost", if self.popout { "Dock" } else { "Pop Out" }, 1, true, cx)));
        let scan_enabled = self.root_choice.is_some() && !self.picker;
        let scan_draft = draft.clone();
        let refresh_draft = draft;
        panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
            .child(self.paint.tracked(Button::new("folder-size-choose").label("Choose folder").track_focus(&self.choose_focus).tab_stop(true).disabled(self.picker)
                .on_click({ let mount = self.mount.clone(); cx.listener(move |view, _, window, cx| {
                    if mount.is_current() && mount.matches(&view.mount) && view.picker_attempt == picker_attempt { view.choose(window, cx); }
                }) }), "choose", "Choose folder", 2, &self.choose_focus, cx))
            .child(self.paint.button(Button::new("folder-size-scan").label("Scan").disabled(!scan_enabled)
                .on_click({ let mount = self.mount.clone(); cx.listener(move |view, _, window, cx| { if mount.is_current() && mount.matches(&view.mount) { if let Some(draft) = scan_draft.clone() { view.scan(draft, generation, window, cx); } } }) }), "scan", "Scan", 3, scan_enabled, cx))
            .child(self.paint.button(Button::new("folder-size-refresh").label("Refresh").disabled(!scan_enabled)
                .on_click({ let mount = self.mount.clone(); cx.listener(move |view, _, window, cx| { if mount.is_current() && mount.matches(&view.mount) { if let Some(draft) = refresh_draft.clone() { view.scan(draft, generation, window, cx); } } }) }), "refresh", "Refresh", 4, scan_enabled, cx))
            .child(self.paint.button(Button::new("folder-size-cancel").label("Cancel").disabled(!snapshot.is_busy())
                .on_click({ let mount = self.mount.clone(); cx.listener(move |view, _, window, cx| { if mount.is_current() && mount.matches(&view.mount) && view.session.view().generation() == generation && view.gesture_current(window, cx) { let _ = view.session.cancel(); cx.notify(); } }) }), "cancel", "Cancel", 5, snapshot.is_busy(), cx))
            .child(actions::toolbar(self, cx))
            .child(self.paint.tracked(recursive_toggle.track_focus(&self.recursive_focus), "recursive", "Include subfolders", 8, &self.recursive_focus, cx))
            .child(self.paint.button(Button::new("folder-size-close").label("Close").on_click({ let mount = self.mount.clone(); cx.listener(move |view, _, window, cx| {
                if mount.is_current() && mount.matches(&view.mount) && view.gesture_current(window, cx) { view.close(window, cx); }
            }) }), "close", "Close", 9, true, cx)));
        panel = panel.child(report::path_label("folder-size-root", self.root_choice.as_ref().map_or_else(|| "No folder selected".into(), |root| root.as_path().display().to_string())));
        if let Some(message) = &self.message { panel = panel.child(Label::new(message.clone())); }
        if show_report {
            panel = panel.child(Label::new(format!("{} · {}", session_status_label(snapshot.status()),
                if self.report_recursive { "Including subfolders" } else { "Top folder only" })));
            if let Some(projection) = self.report_ui.report.projection()
                .filter(|projection| self.session.publication_guard().is_current(projection.key())) {
                let counts = projection.counts();
                panel = panel.child(Label::new(format!("{} bytes · {} entries · {} files · {} directories scanned · {} inaccessible · {} excluded · {} issues",
                    projection.total_logical_bytes(), counts.entries(), counts.files(), counts.scanned(), counts.inaccessible(),
                    counts.reparse() + counts.cloud(), counts.issues())).id("folder-size-report-summary"));
            }
            if let Some(error) = snapshot.error() { panel = panel.child(Label::new(format!("Scan failed: {error}"))); }
            // Dock stages the attached mount while the native window is still retiring.
            // Build the report after that transition, from the same retained session.
            if self.popout || !self.rehosting {
                panel = panel.child(report::ReportPane::new(cx.weak_entity()));
            }
        } else if snapshot.status() == FolderSizeSessionStatus::Idle { panel = panel.child(Label::new("Choose a folder, then select Scan.")); }
        panel.children(publisher)
    }
}
impl RootWindow {
    pub(super) fn open_folder_size_from_file_search(&mut self, source: WeakEntity<super::file_search::FileSearchView>, receipt: super::file_search::SelectionReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        use multi_launcher::file_search::model::FileKind;
        let Some(source) = source.upgrade() else { return; };
        let dialog = window.has_active_dialog(cx);
        let contexts = window.context_stack();
        let state = source.read(cx); let popout = state.is_mounted_in(window.window_handle().window_id(), true);
        if self.restart_admission.is_fenced() || self.action_sheet.is_some() || self.context_favorite_popup.is_some()
            || dialog || context_stack_has_primary(&contexts, "PopupMenu") || context_stack_has_primary(&contexts, "Dialog")
            || context_stack_has_primary(&contexts, "AlertDialog") || !window.is_window_active() || state.rehosting
            || (!popout && !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx))
            || !self.file_search.as_ref().is_some_and(|view| view.entity_id() == receipt.owner)
            || source.entity_id() != receipt.owner || !state.is_mounted_in(window.window_handle().window_id(), popout)
            || receipt.kind != FileKind::Directory || receipt.content_key.is_some()
            || !state.folder_action_is_focused(&receipt, window) || !state.receipt_is_current(&receipt, source.entity_id()) { return; }
        let Some(native) = state.host_native() else { return; };
        if !native_window_is_valid(native) || current_foreground_identity() != Some(native.identity) { return; }
        if !popout && !json_utility::native_host_current(&self.root_visibility,
            self.root_visibility.request_revision.load(Ordering::Acquire), Some(native), false) { return; }
        let Ok(root_path) = ExplicitDirectoryRoot::new(receipt.path.clone()) else { return; };
        let fresh = self.folder_size_view.as_ref().is_none_or(|view| !view.read(cx).open);
        let focus = state.folder_action_focus(&receipt);
        let origin = FileSearchOrigin { receipt, mount: state.mount_receipt(), host: window.window_handle(), native,
            focus, popout, root_revision: self.root_visibility.request_revision.load(Ordering::Acquire), target: HandoffTarget::FolderSize(root_path), fresh };
        let Some(permit) = self.restart_admission.admit() else { return; };
        if let Err(message) = self.open_inherited_folder_size(utility_host::InheritedOrigin::FileSearch(origin), permit, window, cx) {
            source.update(cx, |view, cx| view.report_folder_size_error(message, cx));
        }
    }
    pub(super) fn open_inherited_folder_size(&mut self, origin: utility_host::InheritedOrigin, permit: EffectPermit,
        window: &mut Window, cx: &mut Context<Self>) -> Result<(), &'static str> {
        use utility_host::InheritedOrigin;
        let (native, popout, fresh, require_idle, root_path) = match &origin {
            InheritedOrigin::FileSearch(source) => (source.native, source.popout, source.fresh, false,
                source.folder_root().ok_or("Invalid Folder Size selection.")?),
            #[cfg(windows)]
            InheritedOrigin::Downloads(origin) => (origin.source.native, origin.source.popout, origin.fresh, true, &origin.target),
        };
        if (fresh && self.folder_size_popup.is_some()) || ((fresh || require_idle)
            && self.folder_size_retiring.iter().any(|window| window.native_window.is_none_or(native_window_is_valid))) {
            return Err("The previous Folder Size window is closing.");
        }
        if self.folder_size_view.as_ref().is_some_and(|view| {
            let state = view.read(cx);
            state.host_close_blocked() || ((fresh || require_idle) && state.busy())
                || (require_idle && !fresh && !state.is_mounted_in(
                    self.folder_size_popup.as_ref().map_or(window.window_handle().window_id(), |popup| popup.window.window_id()),
                    self.folder_size_popup.is_some()))
        }) {
            return Err("Folder Size is busy.");
        }
        if self.folder_size_popup.as_ref().is_some_and(|popup| popup.native.is_none_or(|target| !checked_hash_popup_visible(target))) {
            return Err("Restore the Folder Size window and retry.");
        }
        let view = if fresh {
            let root = cx.entity().downgrade(); let visibility = self.root_visibility.clone();
            let admission = self.restart_admission.clone(); let activity = self.activity_center.clone();
            let view = cx.new(|cx| FolderSizeView::new(window, cx, root, Some(native), visibility, admission, activity));
            self.folder_size_view = Some(view.clone()); view
        } else { self.folder_size_view.as_ref().unwrap().clone() };
        if self.folder_size_popup.is_some() {
            self.activate_inherited_folder_size_popup(origin, permit, cx); return Ok(());
        }
        let remembered = multi_launcher::settings::UtilityToolKey::parse("folder-size").ok().is_some_and(|key|
            self.utility_presentations.preference(key).unwrap_or(multi_launcher::settings::RememberedPresentation::Docked)
                == multi_launcher::settings::RememberedPresentation::Popout);
        let prefer_popout = inherited_prefers_popout(popout, fresh, remembered);
        if prefer_popout {
            let mount = view.update(cx, |view, _| { view.rehosting = true; view.staging = fresh; view.mount.clone() });
            self.start_inherited_folder_size_rehost(mount, origin, permit, cx);
        } else {
            view.update(cx, |view, cx| view.prefill(root_path.clone(), cx));
            self.raise_folder_size_workspace(window, cx); cx.notify();
        }
        Ok(())
    }
    pub(super) fn open_folder_size(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced() || window.has_active_dialog(cx) || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || !self.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)) { return; }
        if self.folder_size_popup.is_some() { self.reveal_folder_size_popup(window, cx); return; }
        if let Some(existing) = &self.folder_size_view {
            if existing.read(cx).rehosting { return; }
            if existing.read(cx).open { self.raise_folder_size_workspace(window, cx); cx.notify(); return; }
            if existing.read(cx).busy() { self.launcher_search_error = Some(WAIT.into()); cx.notify(); return; }
        }
        let root = cx.entity().downgrade(); let native = self.native_window;
        let visibility = self.root_visibility.clone(); let admission = self.restart_admission.clone();
        let activity = self.activity_center.clone();
        let view = cx.new(|cx| FolderSizeView::new(window, cx, root, native, visibility, admission, activity));
        self.folder_size_view = Some(view.clone()); self.query_history.reset(); self.raise_folder_size_workspace(window, cx);
        let prefers_popup = multi_launcher::settings::UtilityToolKey::parse("folder-size").ok().is_some_and(|key|
            self.utility_presentations.preference(key).unwrap_or(multi_launcher::settings::RememberedPresentation::Docked)
                == multi_launcher::settings::RememberedPresentation::Popout);
        if prefers_popup { let weak = view.downgrade(); cx.spawn(async move |_, cx| { let _ = weak.update(cx, |view, cx| view.request_rehost(true, cx)); }).detach(); }
        cx.notify();
    }
    fn folder_size_reveal_origin_current(&self, focus: &FocusHandle, host: AnyWindowHandle, require_active: bool, cx: &mut Context<Self>) -> bool {
        if self.root_window.is_none_or(|window| window.window_id() != host.window_id()) || self.restart_admission.is_fenced() { return false; }
        host.update(cx, |_, window, app| {
            (!require_active || window.is_window_active()) && !window.has_active_dialog(app)
                && window.focused(app).as_ref() == Some(focus)
                && self.external_owner_is_current(Some(focus), window, app)
        }).unwrap_or(false)
    }
    fn reveal_folder_size_popup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(popup), Some(view), Some(source)) = (&self.folder_size_popup, &self.folder_size_view, self.native_window) else { return; };
        let Some(native) = popup.native else { return; };
        if view.read(cx).rehosting || current_foreground_identity() != Some(source.identity) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let origin_host = window.window_handle();
        let host = popup.window; let view = view.clone(); let mount = view.read(cx).mount.clone();
        let worker_mount = mount.clone(); let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire); let admission = self.restart_admission.clone();
        let root = cx.entity().downgrade(); let guard = Arc::new(AtomicU64::new(1));
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let origin_current = root.update(cx, |root, cx| root.folder_size_reveal_origin_current(&focus, origin_host, true, cx)).unwrap_or(false);
            if !origin_current || current_foreground_identity() != Some(source.identity) { return; }
            let accepted = activate_for_secondary_window_if(&guard, 1, native, Some(source.identity), &||
                worker_mount.is_current() && !admission.is_fenced()
                    && json_utility::native_host_current(&visibility, revision, Some(source), false));
            if !accepted || current_foreground_identity() != Some(native.identity) || !mount.is_current() { return; }
            let current = root.update(cx, |root, cx| root.folder_size_popup.as_ref().is_some_and(|popup| popup.window.window_id() == host.window_id() && popup.native == Some(native))
                && root.folder_size_view.as_ref().is_some_and(|v| v.entity_id() == view.entity_id()) && !root.restart_admission.is_fenced()
                && view.read(cx).is_mounted_in(host.window_id(), true)
                && root.folder_size_reveal_origin_current(&focus, origin_host, false, cx)).unwrap_or(false);
            if current { let _ = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if mount.is_current() && view.is_mounted_in(window.window_handle().window_id(), true) { view.focus_host(window, cx); cx.notify(); }
            }); }
        }).detach();
    }
}

#[cfg(test)]
mod tests {
    use super::{current_provider, escape_disposition, inherited_prefers_popout, picker_current, prefill_changes_root, rehost_allowed, session_status_label, EscapeDisposition, ScanDraft};
    use multi_launcher::plugin::Plugin;
    #[test]
    fn exact_installed_folder_size_admission_and_forgery() {
        let plugin = multi_launcher::plugins::folder_size::FolderSizePlugin;
        let row = plugin.search("FolderSize").pop().unwrap();
        assert!(current_provider("FolderSize", &row, None, None));
        assert!(!current_provider("foldersize extra", &row, None, None));
        assert!(current_provider("kind:foldersize foldersize", &row, None, None));
        let mut forged = row.clone(); forged.args = Some("forged".into());
        assert!(!current_provider("foldersize", &forged, None, None));
        assert!(!current_provider("foldersize", &row, Some(&std::collections::HashSet::new()), None));
    }
    #[test]
    fn selected_root_and_recursive_flag_freeze_and_picker_receipts_retire() {
        let owner = super::super::utility_mount::MountOwner::default();
        let mount = owner.attach();
        assert!(picker_current(&mount, 4, 4, true, true));
        assert!(!picker_current(&mount, 4, 5, true, true));
        let root = multi_launcher::batch_rename::ExplicitDirectoryRoot::new(std::env::temp_dir()).unwrap();
        let session = multi_launcher::folder_size::FolderSizeSession::new(|| {});
        assert!(!session.view().is_busy());
        assert!(ScanDraft::freeze(None, true).is_none());
        let draft = ScanDraft::freeze(Some(&root), true).unwrap();
        assert!(!session.view().is_busy(), "selecting or freezing a root does not scan");
        assert_eq!(draft.root.as_path(), root.as_path()); assert!(draft.recursive);
        assert!(super::scan_receipt_current(&draft, Some(&draft), 1, 1));
        assert!(!super::scan_receipt_current(&draft, Some(&draft), 1, 2));
        let changed = ScanDraft::freeze(Some(&root), false).unwrap();
        assert!(!super::scan_receipt_current(&draft, Some(&changed), 1, 1));
        owner.retire(); assert!(!picker_current(&mount, 4, 4, true, true));
    }
    #[test]
    fn rehost_keeps_scan_draft_but_rotates_mount_and_blocks_picker() {
        let owner = super::super::utility_mount::MountOwner::default();
        let old = owner.attach();
        let root = multi_launcher::batch_rename::ExplicitDirectoryRoot::new(std::env::temp_dir()).unwrap();
        let draft = ScanDraft::freeze(Some(&root), true).unwrap();
        assert!(rehost_allowed(true, false, false, false, false, true, &old));
        assert!(!rehost_allowed(true, false, true, false, false, true, &old));
        let next = owner.attach();
        assert!(!rehost_allowed(true, false, false, false, false, true, &old));
        assert!(rehost_allowed(true, false, false, false, true, false, &next));
        assert_eq!(ScanDraft::freeze(Some(&root), true).unwrap().root, draft.root);
    }
    #[test]
    fn inherited_prefill_preserves_same_root_and_respects_current_host() {
        let root = multi_launcher::batch_rename::ExplicitDirectoryRoot::new(std::env::temp_dir()).unwrap();
        let other = multi_launcher::batch_rename::ExplicitDirectoryRoot::new(std::env::temp_dir().join("folder-size-other")).unwrap();
        assert!(!prefill_changes_root(Some(&root), &root));
        assert!(prefill_changes_root(Some(&root), &other));
        assert!(prefill_changes_root(None, &root));
        assert!(inherited_prefers_popout(true, false, false));
        assert!(inherited_prefers_popout(false, true, true));
        assert!(!inherited_prefers_popout(false, false, true));
    }
    #[test]
    fn held_escape_cannot_close_a_pane_after_menu_dismissal() {
        assert_eq!(escape_disposition(true, false), EscapeDisposition::DismissMenu);
        assert_eq!(escape_disposition(false, true), EscapeDisposition::Hold);
        assert_eq!(escape_disposition(false, false), EscapeDisposition::Close);
    }
    #[test]
    fn session_status_labels_match_stock_wording() {
        use multi_launcher::folder_size::FolderSizeSessionStatus as Status;
        assert_eq!(session_status_label(Status::Idle), "Ready");
        assert_eq!(session_status_label(Status::Scanning), "Scanning…");
        assert_eq!(session_status_label(Status::RefreshQueued), "Refresh queued; current native call is settling…");
        assert_eq!(session_status_label(Status::Cancelled), "Cancelled — last verified subtotal is frozen.");
        assert_eq!(session_status_label(Status::Complete), "Complete");
        assert_eq!(session_status_label(Status::Partial), "Partial — some entries could not be measured.");
        assert_eq!(session_status_label(Status::Failed), "Failed — no complete result was produced.");
        assert_eq!(session_status_label(Status::Closed), "Session closed");
    }
}
