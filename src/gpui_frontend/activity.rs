use super::*;
use multi_launcher::activity::{ActivityCancelResult, ActivityCenter, ActivityKey, ActivityLifecycle, ActivityOperation, ActivityOwner, ActivityRow, ActivitySnapshot};
use gpui_kit::KeyUpEvent;

const REFRESH: Duration = Duration::from_millis(250);

fn refresh_is_current(open: bool, active: bool, visible: bool, in_viewport: bool, expected: u64, actual: u64) -> bool {
    open && active && visible && in_viewport && expected == actual
}

fn eligible_cancel(row: &ActivityRow, key: ActivityKey, current_hash: Option<u64>) -> bool {
    row.key == key && (key.owner() != ActivityOwner::Hash
        || (row.operation == ActivityOperation::CalculateHash && current_hash == Some(key.incarnation().get())))
        && row.can_cancel && !row.lifecycle.is_terminal() && row.lifecycle != ActivityLifecycle::Cancelling
}

fn row_element_ids(operation_id: u64) -> (String, String) {
    (format!("activity-row-{operation_id}"), format!("activity-row-label-{operation_id}"))
}

fn inbox_filter(snapshot: &ActivitySnapshot, id: u64, generation: u64) -> Option<&'static str> {
    snapshot.rows.iter().find(|row| {
        row.key.operation_id().get() == id && row.key.incarnation().get() == generation
    }).map(|row| row.operation.label())
}

fn matches_filter(row: &ActivityRow, needle: &str) -> bool {
    let needle = needle.trim().to_ascii_lowercase();
    let resources = row.resources;
    let mut fields = vec![row.key.owner().label().to_owned(), row.operation.label().to_owned(),
        row.lifecycle.label().to_owned(), row.retirement.label().to_owned(), format_elapsed(row.elapsed),
        format!("owner accounted {} estimate {}", bytes(resources.owner_accounted_bytes), bytes(resources.estimated_bytes))];
    if let Some(diagnostic) = row.diagnostic { fields.push(diagnostic.label().into()); }
    if let Some(progress) = row.progress {
        fields.push(format!("{} {} {}", progress.completed, progress.total.map_or_else(String::new, |n| n.to_string()), progress.unit.label()));
    }
    needle.is_empty() || fields.iter().any(|field| field.to_ascii_lowercase().contains(&needle))
}

fn bytes(value: Option<u64>) -> String {
    value.map_or_else(|| "unknown".into(), |n| format!("{n} B"))
}

fn memory_labels((working, private): (Option<u64>, Option<u64>), pinboard: Option<u64>) -> [String; 3] {
    [
        format!("Current process working set: {}", bytes(working)),
        format!("Current process private bytes (Windows): {}", bytes(private)),
        format!("Pinboard-accounted image bytes (global): {}", bytes(pinboard)),
    ]
}

fn format_elapsed(elapsed: Option<Duration>) -> String {
    elapsed.map_or_else(|| "Elapsed unknown".into(), |d| format!("{:.1}s", d.as_secs_f32()))
}

fn action_edge_current(expected_epoch: u64, actual_epoch: u64, native: bool, visible: bool, admitted: bool) -> bool {
    expected_epoch == actual_epoch && native && visible && admitted
}

fn sanitized_diagnostics(snapshot: &ActivitySnapshot) -> String {
    snapshot.rows.iter().map(|row| format!("{} | {} | {} | {} | {} | {} | {}",
        row.key.owner().label(), row.operation.label(), row.lifecycle.label(), row.retirement.label(),
        row.elapsed.map_or_else(|| "unknown".into(), |d| format!("{:.1}s", d.as_secs_f32())),
        row.progress.map_or_else(|| "progress unavailable".into(), |p| match p.total {
            Some(total) => format!("{} / {} {}", p.completed, total, p.unit.label()),
            None => format!("{} {}", p.completed, p.unit.label()),
        }), row.diagnostic.map_or("no diagnostic", |d| d.label()))).collect::<Vec<_>>().join("\n")
}

fn owner_available(owner: ActivityOwner) -> bool {
    match owner {
        ActivityOwner::Indexing | ActivityOwner::FileSearch | ActivityOwner::Table
        | ActivityOwner::DuplicateFinder | ActivityOwner::Hash | ActivityOwner::Rename
        | ActivityOwner::SearchReplace | ActivityOwner::Xml | ActivityOwner::FolderCompare
        | ActivityOwner::HotFolder | ActivityOwner::Screenshot | ActivityOwner::Ocr
        | ActivityOwner::LivePin | ActivityOwner::Macro | ActivityOwner::FolderSize
        | ActivityOwner::Recording => true,
        ActivityOwner::FileTransfer => cfg!(windows),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavigationReceipt {
    Tool,
    LauncherFocus,
    Diff(super::diff_view::ActivityDiffReceipt),
    Screenshot(u64, floating_workspace::MountIdentity),
    #[cfg(windows)]
    Transfer(multi_launcher::file_transfer::TransferJobId),
}

fn navigation_still_current(key_current: bool, expected: NavigationReceipt, actual: Option<NavigationReceipt>) -> bool {
    key_current && actual == Some(expected)
}

fn closed_activity_current(open: bool, expected: u64, actual: u64) -> bool {
    !open && expected == actual
}

#[cfg(any(windows, test))]
fn exact_job_for_key<T: Copy>(mut jobs: impl Iterator<Item = (Option<ActivityKey>, T)>, key: ActivityKey) -> Option<T> {
    jobs.find_map(|(activity, id)| (activity == Some(key)).then_some(id))
}

#[cfg(windows)]
fn exact_transfer_job(
    snapshot: &multi_launcher::file_transfer::TransferQueueSnapshot,
    key: ActivityKey,
) -> Option<multi_launcher::file_transfer::TransferJobId> {
    exact_job_for_key(snapshot.active.iter().chain(&snapshot.queued).chain(&snapshot.history)
        .map(|job| (job.activity, job.id)), key)
}

fn navigation_receipt(root: &RootWindow, key: ActivityKey, cx: &App) -> Option<NavigationReceipt> {
    if !owner_available(key.owner()) { return None; }
    match key.owner() {
        ActivityOwner::Indexing | ActivityOwner::Ocr => Some(NavigationReceipt::LauncherFocus),
        ActivityOwner::FolderCompare => root.activity_diff_receipt(cx).map(NavigationReceipt::Diff),
        ActivityOwner::FileSearch if root.plugin_membership_uncertain || !root.file_search_membership_enabled() => None,
        ActivityOwner::Macro if !root.mkmacro_open_allowed() => None,
        ActivityOwner::Screenshot => root.screenshot_editors.iter().filter_map(|(&id, editor)| {
            let mount = editor.read(cx).activity_mount()?;
            root.floating_workspace_mount_is_current(
                floating_workspace::FloatingWindowKey::ScreenshotEditor(id), mount, cx,
            ).then_some((id, mount))
        }).max_by_key(|(id, _)| *id).map(|(id, mount)| NavigationReceipt::Screenshot(id, mount)),
        ActivityOwner::HotFolder if root.plugin_membership_uncertain
            || root.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "hotfolder")
            || root.hotfolder_control_pending.is_some()
            || root.enabled_plugins.as_ref().is_some_and(|enabled| !enabled.contains("hotfolder")) => None,
        #[cfg(windows)]
        ActivityOwner::FileTransfer => {
            let snapshot = root.transfer_jobs.lock().unwrap_or_else(std::sync::PoisonError::into_inner).snapshot();
            exact_transfer_job(&snapshot, key).map(NavigationReceipt::Transfer)
        }
        _ => Some(NavigationReceipt::Tool),
    }
}

fn cancel_exact_hash(center: &ActivityCenter, rendered: &[ActivityRow], key: ActivityKey, current_hash: Option<u64>) -> ActivityCancelResult {
    if !rendered.iter().any(|row| eligible_cancel(row, key, current_hash))
        || !center.snapshot().rows.iter().any(|row| eligible_cancel(row, key, current_hash)) {
        return ActivityCancelResult::Stale;
    }
    center.request_cancel(key)
}

pub(super) fn provider_is_current(query: &str, action: &Action, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    let plugin = multi_launcher::plugins::activity::ActivityPlugin;
    super::search_providers::search_routed(
        [&plugin as &dyn multi_launcher::plugin::Plugin], query, enabled, caps,
    ).iter().any(|(name, row)| name == "activity" && row == action)
        && matches!(parse_action(action), Ok(Command::Dialog(DialogCommand::Activity)))
}

pub(super) struct ActivityView {
    pub(super) open: bool,
    root: WeakEntity<RootWindow>,
    center: ActivityCenter,
    hash_session: Arc<Mutex<HashSession>>,
    visibility: RootVisibility,
    focus: FocusHandle,
    close_focus: FocusHandle,
    return_focus: Option<FocusHandle>,
    return_scroll: Option<Point<Pixels>>,
    scroll: ScrollHandle,
    root_scroll: ScrollHandle,
    viewport_visible: bool,
    measured_visible: Rc<Cell<bool>>,
    rows: Vec<ActivityRow>,
    snapshot: ActivitySnapshot,
    memory: (Option<u64>, Option<u64>),
    sampling: bool,
    filter: Entity<InputState>,
    cancel_status: Option<&'static str>,
    refresh_epoch: u64,
    escape_waiting: bool,
    _subscriptions: Vec<Subscription>,
}

impl ActivityView {
    fn admit_action(&self, expected_view: EntityId, epoch: u64, window: &mut Window, cx: &mut Context<Self>) -> Option<EffectPermit> {
        if expected_view != cx.entity_id() || !refresh_is_current(self.open,
            self.visibility.active.load(Ordering::Acquire), self.visibility.visible.load(Ordering::Acquire),
            self.viewport_visible && self.measured_visible.get(), epoch, self.refresh_epoch)
            || !window.is_window_active() || window.has_active_prompt() || window.has_active_dialog(cx) { return None; }
        let contexts = window.context_stack();
        if ["PopupMenu", "Dialog", "AlertDialog", "List"].iter().any(|name| context_stack_has_primary(&contexts, name)) { return None; }
        self.root.update(cx, |root, _| {
            if !root.activity_view.as_ref().is_some_and(|view| view.entity_id() == expected_view)
                || !root.root_window.is_some_and(|handle| handle.window_id() == window.window_handle().window_id())
                || root.favorites_toolbar_visibility_revision(window).is_none()
                || !root.restart_admission.is_ready() || root.action_sheet.is_some()
                || root.context_favorite_popup.is_some() { return None; }
            root.restart_admission.admit()
        }).ok().flatten()
    }

    fn clear_history(&mut self, view: EntityId, epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(_permit) = self.admit_action(view, epoch, window, cx) else { return; };
        self.center.clear_terminal_history();
        self.refresh(epoch, cx);
    }

    fn copy_diagnostics(&mut self, view: EntityId, epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(_permit) = self.admit_action(view, epoch, window, cx) else { return; };
        let Some(root) = self.root.upgrade() else { return; };
        let (Some(native), admission) = ({
            let root = root.read(cx);
            (root.native_window, root.restart_admission.clone())
        }) else { return; };
        if checked_native_window(window).ok().flatten() != Some(native) { return; }
        let text = sanitized_diagnostics(&self.center.snapshot());
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        let result = ArboardClipboardBackend.write_text_acquired_if(&text, &|| {
            action_edge_current(epoch, self.refresh_epoch,
                native_window_is_valid(native) && current_foreground_identity() == Some(native.identity),
                self.visibility.is_current(revision, true), self.open && !admission.is_fenced())
        });
        self.cancel_status = Some(match result {
            Ok(true) => "Sanitized diagnostics copied.",
            Ok(false) => "Copy was superseded.",
            Err(_) => "Could not copy diagnostics.",
        });
        cx.notify();
    }

    fn navigate(&mut self, key: ActivityKey, view: EntityId, epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(permit) = self.admit_action(view, epoch, window, cx) else { return; };
        let Some(root_entity) = self.root.upgrade() else { return; };
        let Some(native) = root_entity.read(cx).native_window else { return; };
        if checked_native_window(window).ok().flatten() != Some(native) { return; }
        let revision = self.visibility.request_revision.load(Ordering::Acquire);
        let Some(receipt) = navigation_receipt(root_entity.read(cx), key, cx) else { return; };
        if !self.rows.iter().any(|row| row.key == key)
            || !self.center.snapshot().rows.iter().any(|row| row.key == key) { return; }
        let root = self.root.clone();
        self.close(window, cx);
        let closed_epoch = self.refresh_epoch;
        window.defer(cx, move |window, app| {
            let _permit = permit;
            let _ = root.update(app, |root, cx| {
                if root.restart_admission.is_fenced() || !window.is_window_active()
                    || window.has_active_prompt() || window.has_active_dialog(cx)
                    || root.native_window != Some(native) || !native_window_is_valid(native)
                    || current_foreground_identity() != Some(native.identity)
                    || checked_native_window(window).ok().flatten() != Some(native)
                    || !root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                    || !root.root_visibility.is_current(revision, true)
                    || root.action_sheet.is_some() || root.context_favorite_popup.is_some()
                    || !root.activity_view.as_ref().is_some_and(|v| {
                        let v = v.read(cx);
                        closed_activity_current(v.open, closed_epoch, v.refresh_epoch)
                    }) { return; }
                let key_current = root.activity_center.snapshot().rows.iter().any(|row| row.key == key);
                if !navigation_still_current(key_current, receipt, navigation_receipt(root, key, cx)) {
                    let owner = cx.weak_entity();
                    window.defer(cx, move |window, app| {
                        let _ = owner.update(app, |root, cx| {
                            if root.restart_admission.is_fenced() || !window.is_window_active()
                                || window.has_active_prompt() || window.has_active_dialog(cx)
                                || root.native_window != Some(native) || !native_window_is_valid(native)
                                || current_foreground_identity() != Some(native.identity)
                                || checked_native_window(window).ok().flatten() != Some(native)
                                || !root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                                || !root.root_visibility.is_current(revision, true)
                                || root.action_sheet.is_some() || root.context_favorite_popup.is_some()
                                || !root.activity_view.as_ref().is_some_and(|view| {
                                    let view = view.read(cx);
                                    closed_activity_current(view.open, closed_epoch, view.refresh_epoch)
                                }) { return; }
                            root.open_activity(None, window, cx);
                            if let Some(view) = &root.activity_view {
                                view.update(cx, |view, cx| {
                                    view.cancel_status = Some(if key.owner() == ActivityOwner::FileTransfer {
                                        "Transfer activity has expired."
                                    } else {
                                        "This activity is no longer available."
                                    });
                                    cx.notify();
                                });
                            }
                        });
                    });
                    return;
                }
                match key.owner() {
                    ActivityOwner::Indexing | ActivityOwner::Ocr => root.query.focus_handle(cx).focus(window, cx),
                    ActivityOwner::FolderCompare => {
                        if let NavigationReceipt::Diff(receipt) = receipt {
                            root.reveal_activity_diff(receipt, key, window, cx);
                        }
                    }
                    ActivityOwner::Screenshot => {
                        if let NavigationReceipt::Screenshot(id, mount) = receipt {
                            root.raise_floating_workspace_window(
                                floating_workspace::FloatingWindowKey::ScreenshotEditor(id), mount, window, cx,
                            );
                            if let Some(editor) = root.screenshot_editors.get(&id) {
                                editor.update(cx, |editor, cx| editor.focus_activity_editor(mount, window, cx));
                            }
                        }
                    }
                    ActivityOwner::HotFolder => root.open_hotfolder_view(window, cx),
                    ActivityOwner::Recording => root.reveal_activity_recorder(window, cx),
                    ActivityOwner::LivePin => { let _ = root.open_pinboard_list(window, cx); }
                    #[cfg(windows)]
                    ActivityOwner::FileTransfer => {
                        if let NavigationReceipt::Transfer(job) = receipt {
                            root.open_file_operations_center_view(None, window, cx);
                            if let Some(view) = &root.file_operations_center_view {
                                view.update(cx, |view, cx| view.focus_activity_job(job, cx));
                            }
                        }
                    }
                    ActivityOwner::FileSearch => root.open_file_search(window, cx),
                    ActivityOwner::FolderSize => root.open_folder_size(window, cx),
                    ActivityOwner::Table => {
                        let profile = root.table_utility_view.as_ref().map(|view| view.read(cx).profile())
                            .unwrap_or(multi_launcher::table_utility::TableUtilityProfile::Table);
                        let _ = root.open_table_utility(profile, window, cx);
                    }
                    ActivityOwner::DuplicateFinder => root.open_duplicate_finder(window, cx),
                    ActivityOwner::Hash => root.run_hash_generator_open(window, cx),
                    ActivityOwner::Rename => root.open_batch_rename_view(window, cx),
                    ActivityOwner::SearchReplace => root.open_search_replace_view(window, cx),
                    ActivityOwner::Xml => root.open_xml_toolkit(window, cx),
                    ActivityOwner::Macro => root.open_mkmacro(window, cx),
                    _ => {}
                }
            });
        });
    }

    pub(super) fn new(window: &mut Window, cx: &mut Context<Self>, root: WeakEntity<RootWindow>,
        center: ActivityCenter, hash_session: Arc<Mutex<HashSession>>, visibility: RootVisibility, root_scroll: ScrollHandle) -> Self {
        let focus = cx.focus_handle();
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Filter activity"));
        let subscriptions = vec![
            cx.subscribe_in(&filter, window, |view, _, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
                let _ = view;
            }),
            cx.on_focus_out(&focus, window, |this, _, _, _| this.escape_waiting = false),
            cx.observe_window_activation(window, |this, window, _| {
                if !window.is_window_active() { this.escape_waiting = false; }
            }),
        ];
        Self { open: false, root, center, hash_session, visibility, focus, close_focus: cx.focus_handle(),
            return_focus: None, return_scroll: None, scroll: ScrollHandle::new(), root_scroll,
            viewport_visible: false, measured_visible: Rc::new(Cell::new(false)), rows: Vec::new(), snapshot: ActivitySnapshot::default(), filter, cancel_status: None,
            memory: (None, None), sampling: false,
            refresh_epoch: 0, escape_waiting: false, _subscriptions: subscriptions }
    }

    pub(super) fn show(&mut self, origin: Option<FocusHandle>, scroll: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open {
            self.open = true;
            self.return_focus = origin;
            self.return_scroll = Some(scroll);
            self.cancel_status = None;
            self.scroll.set_offset(point(px(0.0), px(0.0)));
        }
        self.close_focus.focus(window, cx);
        self.resume(cx);
    }

    pub(super) fn resume(&mut self, cx: &mut Context<Self>) {
        self.refresh_epoch = self.refresh_epoch.wrapping_add(1).max(1);
        let epoch = self.refresh_epoch;
        if !self.refresh(epoch, cx) { return; }
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                cx.background_executor().timer(REFRESH).await;
                match owner.update(cx, |view, cx| view.refresh(epoch, cx)) {
                    Ok(true) => {}
                    _ => break,
                }
            }
        }).detach();
    }

    fn refresh(&mut self, epoch: u64, cx: &mut Context<Self>) -> bool {
        if !refresh_is_current(self.open, self.visibility.active.load(Ordering::Acquire),
            self.visibility.visible.load(Ordering::Acquire), self.viewport_visible, epoch, self.refresh_epoch) {
            return false;
        }
        self.snapshot = self.center.snapshot();
        self.rows = self.snapshot.rows.clone();
        if !self.sampling {
            self.sampling = true;
            let sample = cx.background_executor().spawn(async {
                multi_launcher::activity::sample_current_process_memory()
            });
            cx.spawn(async move |weak, cx| {
                let memory = sample.await;
                let _ = weak.update(cx, |view, cx| {
                    view.sampling = false;
                    if refresh_is_current(view.open, view.visibility.active.load(Ordering::Acquire),
                        view.visibility.visible.load(Ordering::Acquire), view.viewport_visible && view.measured_visible.get(),
                        epoch, view.refresh_epoch) && view.memory != memory {
                        view.memory = memory;
                        cx.notify();
                    }
                });
            }).detach();
        }
        cx.notify();
        true
    }

    fn viewport_changed(&mut self, visible: bool, cx: &mut Context<Self>) {
        if self.viewport_visible == visible { return; }
        self.viewport_visible = visible;
        if visible { self.resume(cx); }
        else { self.refresh_epoch = self.refresh_epoch.wrapping_add(1); }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open { return; }
        let owned = window.is_window_active() && self.focus.contains_focused(window, cx);
        self.open = false;
        self.viewport_visible = false;
        self.measured_visible.set(false);
        self.refresh_epoch = self.refresh_epoch.wrapping_add(1);
        self.rows.clear();
        self.memory = (None, None);
        self.cancel_status = None;
        let origin = self.return_focus.take();
        let offset = self.return_scroll.take();
        let _ = self.root.update(cx, |root, cx| {
            panel_stack::retire(&mut root.panel_stack, Panel::ActivityDialog);
            if owned && !root.restart_admission.is_fenced() {
                if let Some(origin) = origin.filter(|focus| root.focus_handle.contains(focus, window)) {
                    if let Some(offset) = offset { root.root_scroll.set_offset(offset); }
                    origin.focus(window, cx);
                } else {
                    root.query.focus_handle(cx).focus(window, cx);
                }
            }
            cx.notify();
        });
        cx.notify();
    }

    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>, held: bool) -> bool {
        let contexts = window.context_stack();
        if !self.open || !self.focus.contains_focused(window, cx) || window.has_active_dialog(cx)
            || context_stack_has_primary(&contexts, "PopupMenu") || context_stack_has_primary(&contexts, "Dialog")
            || context_stack_has_primary(&contexts, "AlertDialog") || context_stack_has_primary(&contexts, "List") {
            return false;
        }
        if !held && !self.escape_waiting { self.escape_waiting = true; self.close(window, cx); }
        true
    }

    fn cancel(&mut self, key: ActivityKey, expected_view: EntityId, epoch: u64, window: &mut Window, cx: &mut Context<Self>) {
        let Some(_permit) = self.admit_action(expected_view, epoch, window, cx) else { return; };
        let current_hash = self.hash_session.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
            .current_request_id().map(|id| id.get());
        let result = cancel_exact_hash(&self.center, &self.rows, key, current_hash);
        self.cancel_status = Some(match result {
            ActivityCancelResult::Requested => "Cancellation requested.",
            ActivityCancelResult::HandlerFailed => "Could not request cancellation.",
            ActivityCancelResult::Unsupported | ActivityCancelResult::Stale | ActivityCancelResult::Terminal => "This operation is no longer cancellable.",
        });
        self.refresh(epoch, cx);
    }
}

impl RootWindow {
    pub(super) fn open_inbox_activity(
        &mut self, id: u64, generation: u64, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if self.restart_admission.is_fenced() { return false; }
        let Some(label) = inbox_filter(&self.activity_center.snapshot(), id, generation) else {
            return false;
        };
        self.open_activity(window.focused(cx), window, cx);
        let Some(view) = self.activity_view.as_ref() else { return false; };
        view.update(cx, |view, cx| {
            if !view.open { return false; }
            view.filter.update(cx, |input, cx| input.set_value(label, window, cx));
            view.scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
            true
        })
    }

    pub(super) fn open_activity(&mut self, origin: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced() { return; }
        let view = if let Some(view) = &self.activity_view { view.clone() } else {
            let root = cx.entity().downgrade();
            let center = self.activity_center.clone();
            let hash_session = self.hash_session.clone();
            let visibility = self.root_visibility.clone();
            let root_scroll = self.root_scroll.clone();
            let view = cx.new(|cx| ActivityView::new(window, cx, root, center, hash_session, visibility, root_scroll));
            self.activity_view = Some(view.clone());
            view
        };
        let origin = origin.filter(|focus| self.focus_handle.contains(focus, window));
        let offset = self.root_scroll.offset();
        view.update(cx, |view, cx| view.show(origin, offset, window, cx));
        panel_stack::promote(&mut self.panel_stack, Panel::ActivityDialog);
        let index = self.inline_slots(cx).activity;
        self.root_scroll.scroll_to_top_of_item(index);
        cx.notify();
    }
}

impl Render for ActivityView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root_scroll = self.root_scroll.clone();
        let measured = self.measured_visible.clone();
        let owner = cx.entity().downgrade();
        let view_id = cx.entity_id();
        let epoch = self.refresh_epoch;
        let current_hash = self.hash_session.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
            .current_request_id().map(|id| id.get());
        let needle = self.filter.read(cx).value().to_string();
        let root = self.root.upgrade();
        let pinboard = root.as_ref().map(|root| root.read(cx).pinboard.read(cx).image_bytes() as u64);
        let rows = self.rows.iter().filter(|row| matches_filter(row, &needle)).map(|row| {
            let key = row.key;
            let can_navigate = root.as_ref().is_some_and(|root| navigation_receipt(root.read(cx), key, cx).is_some());
            let (row_id, label_id) = row_element_ids(key.operation_id().get());
            let progress = row.progress
                .map(|progress| match progress.total {
                    Some(total) => format!(" · {} / {} {}", progress.completed, total, progress.unit.label()),
                    None => format!(" · {} {}", progress.completed, progress.unit.label()),
                }).unwrap_or_default();
            div().id(SharedString::from(row_id)).flex().flex_row().flex_wrap().items_center().gap_2().w_full()
                .child(Label::new(format!("{} · {} · {} · {} · {}{}", key.owner().label(), row.operation.label(),
                    row.lifecycle.label(), row.retirement.label(), format_elapsed(row.elapsed), progress)).id(SharedString::from(label_id)))
                .child(Label::new(format!("Owner-accounted: {} · Estimate: {}", bytes(row.resources.owner_accounted_bytes), bytes(row.resources.estimated_bytes)))
                    .id(format!("activity-resources-{}", key.operation_id().get())))
                .children(row.diagnostic.map(|d| Label::new(d.label()).id(format!("activity-diagnostic-{}", key.operation_id().get()))))
                .when(!can_navigate && key.owner() == ActivityOwner::Screenshot, |line|
                    line.child(Label::new("No screenshot editor is open.").id(format!("activity-no-editor-{}", key.operation_id().get()))))
                .when(cfg!(windows) && !can_navigate && key.owner() == ActivityOwner::FileTransfer, |line|
                    line.child(Label::new("Transfer activity has expired.").id(format!("activity-expired-{}", key.operation_id().get()))))
                .when(can_navigate, |line| line.child(
                    Button::new(SharedString::from(format!("activity-open-{}", key.operation_id().get())))
                        .label("Open owner tool").tab_stop(true)
                        .on_click(cx.listener(move |this, _, window, cx| this.navigate(key, view_id, epoch, window, cx)))
                ))
                .when(eligible_cancel(row, key, current_hash), |line| line.child(
                    Button::new(SharedString::from(format!("activity-cancel-{}", key.operation_id().get())))
                        .label("Cancel current operation").tab_stop(true)
                        .on_click(cx.listener(move |this, _, window, cx| this.cancel(key, view_id, epoch, window, cx)))
                ))
        }).collect::<Vec<_>>();
        div().id("activity-pane").relative().key_context("ActivityPane").track_focus(&self.focus)
            .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && event.keystroke.modifiers == Modifiers::default()
                    && this.escape(window, cx, event.is_held) { cx.stop_propagation(); }
            }))
            .capture_key_up(cx.listener(|this, event: &KeyUpEvent, _, _| {
                if event.keystroke.key == "escape" { this.escape_waiting = false; }
            }))
            .capture_action(cx.listener(|this, _: &gpui_kit::base::input::Escape, window, cx| {
                if this.escape(window, cx, false) { cx.stop_propagation(); }
            }))
            .flex().flex_col().gap_2().w_full().p_3()
            .child(Label::new("Activity"))
            .child(div().flex().flex_wrap().gap_2().items_center()
                .child(Label::new("Filter").id("activity-filter-label"))
                .child(Input::new(&self.filter).small().aria_label("Filter activity").w(px(190.)))
                .child(Button::new("activity-clear").small().label("Clear history")
                    .on_click(cx.listener(move |this, _, window, cx| this.clear_history(view_id, epoch, window, cx))))
                .child(Button::new("activity-copy").small().label("Copy sanitized diagnostics")
                    .on_click(cx.listener(move |this, _, window, cx| this.copy_diagnostics(view_id, epoch, window, cx)))))
            .children(memory_labels(self.memory, pinboard).into_iter().enumerate()
                .map(|(index, text)| Label::new(text).id(("activity-memory", index))))
            .children(self.snapshot.omissions_by_owner.iter().enumerate().map(|(index, omitted)|
                Label::new(format!("{}: {} active and {} terminal facts omitted", omitted.owner.label(), omitted.active, omitted.terminal))
                    .id(("activity-omitted", index))))
            .child(Button::new("activity-close").label("Close").tab_stop(true).track_focus(&self.close_focus)
                .on_click(cx.listener(|this, _, window, cx| this.close(window, cx))))
            .children(self.cancel_status.map(|status| Label::new(status).id("activity-cancel-status")))
            .child(div().id("activity-rows").flex().flex_col().gap_2().max_h(px(300.0))
                .overflow_y_scroll().track_scroll(&self.scroll)
                .when(rows.is_empty(), |body| body.child(Label::new("No matching activity."))).children(rows))
            .child(canvas(move |bounds, window, app| {
                let visible = bounds.intersects(&root_scroll.bounds());
                if measured.replace(visible) != visible {
                    let owner = owner.clone();
                    window.defer(app, move |_, app| {
                        let _ = owner.update(app, |view, cx| view.viewport_changed(visible, cx));
                    });
                }
            }, |_, _, _, _| {}).absolute().size_full())
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn activity_memory_labels_distinguish_unknown_zero_and_accounted_bytes() {
        assert_eq!(super::memory_labels((Some(2048), None), Some(0)), [
            "Current process working set: 2048 B",
            "Current process private bytes (Windows): unknown",
            "Pinboard-accounted image bytes (global): 0 B",
        ]);
    }
    use super::{cancel_exact_hash, eligible_cancel, provider_is_current, refresh_is_current, row_element_ids};
    use multi_launcher::{commands::{Command, DialogCommand, parse_action}, plugin::Plugin, plugins::activity::ActivityPlugin};
    use std::collections::{HashMap, HashSet};

    #[::core::prelude::v1::test]
    fn navigation_owner_coverage_and_exact_job_receipt() {
        use multi_launcher::activity::{ActivityCenter, ActivityIncarnation, ActivityOperation, ActivityOwner, ActivitySlot};
        let owners = [
            ActivityOwner::Indexing, ActivityOwner::FileSearch, ActivityOwner::Table,
            ActivityOwner::DuplicateFinder, ActivityOwner::Hash, ActivityOwner::Rename,
            ActivityOwner::SearchReplace, ActivityOwner::Xml, ActivityOwner::FolderCompare,
            ActivityOwner::HotFolder, ActivityOwner::Screenshot, ActivityOwner::Ocr,
            ActivityOwner::LivePin, ActivityOwner::Macro, ActivityOwner::FolderSize,
            ActivityOwner::Recording,
        ];
        assert!(owners.into_iter().all(super::owner_available));
        assert_eq!(super::owner_available(ActivityOwner::FileTransfer), cfg!(windows));
        let center = ActivityCenter::new();
        let old = center.start(ActivityOwner::FileTransfer, ActivitySlot::Primary,
            ActivityIncarnation::new(1), ActivityOperation::TransferFiles).unwrap();
        let new = center.start(ActivityOwner::FileTransfer, ActivitySlot::Secondary,
            ActivityIncarnation::new(2), ActivityOperation::TransferFiles).unwrap();
        let jobs = [(None, 10), (Some(old.key()), 11), (Some(new.key()), 12)];
        assert_eq!(super::exact_job_for_key(jobs.into_iter(), new.key()), Some(12));
        assert_eq!(super::exact_job_for_key(jobs.into_iter().filter(|(_, id)| *id != 12), new.key()), None);
        assert_eq!(super::exact_job_for_key(jobs.into_iter(), old.key()), Some(11));
    }

    #[::core::prelude::v1::test]
    fn expired_navigation_restores_only_the_same_closed_activity() {
        use super::NavigationReceipt;
        use super::super::diff_view::ActivityDiffReceipt;
        assert!(super::navigation_still_current(true, NavigationReceipt::Tool, Some(NavigationReceipt::Tool)));
        assert!(!super::navigation_still_current(false, NavigationReceipt::Tool, Some(NavigationReceipt::Tool)));
        assert!(!super::navigation_still_current(true, NavigationReceipt::Tool, None));
        assert!(super::closed_activity_current(false, 7, 7));
        assert!(!super::closed_activity_current(true, 7, 7));
        assert!(!super::closed_activity_current(false, 7, 8));
        let diff = NavigationReceipt::Diff(ActivityDiffReceipt::Retained(3, 7));
        assert!(super::navigation_still_current(true, diff, Some(diff)));
        assert!(!super::navigation_still_current(false, diff, Some(diff)));
        assert!(!super::navigation_still_current(true, diff,
            Some(NavigationReceipt::Diff(ActivityDiffReceipt::Retained(3, 8)))));
        assert!(!super::navigation_still_current(true, diff,
            Some(NavigationReceipt::Diff(ActivityDiffReceipt::Retained(4, 7)))));
        assert!(!super::navigation_still_current(true, diff,
            Some(NavigationReceipt::Diff(ActivityDiffReceipt::Cold))));
    }

    #[::core::prelude::v1::test]
    fn action_edges_reject_stale_focus_visibility_and_restart() {
        assert!(super::action_edge_current(3, 3, true, true, true));
        assert!(!super::action_edge_current(3, 4, true, true, true));
        assert!(!super::action_edge_current(3, 3, false, true, true));
        assert!(!super::action_edge_current(3, 3, true, false, true));
        assert!(!super::action_edge_current(3, 3, true, true, false));
    }

    #[::core::prelude::v1::test]
    fn inbox_activity_requires_exact_operation_and_incarnation() {
        use multi_launcher::activity::{ActivityCenter, ActivityIncarnation, ActivityOperation,
            ActivityOwner, ActivitySlot};
        let center = ActivityCenter::new();
        let active = center.start(ActivityOwner::Table, ActivitySlot::Primary,
            ActivityIncarnation::new(17), ActivityOperation::ParseTable).unwrap();
        let id = active.key().operation_id().get();
        let snapshot = center.snapshot();
        assert_eq!(super::inbox_filter(&snapshot, id, 17), Some(ActivityOperation::ParseTable.label()));
        assert_eq!(super::inbox_filter(&snapshot, id, 18), None);
        assert_eq!(super::inbox_filter(&snapshot, id.wrapping_add(1), 17), None);
        assert_eq!(super::inbox_filter(&Default::default(), id, 17), None);
    }

    #[::core::prelude::v1::test]
    fn mixed_owner_projection_clear_and_sanitized_actions() {
        use multi_launcher::activity::{ActivityCenter, ActivityIncarnation, ActivityOperation, ActivityOwner,
            ActivityOutcome, ActivityResourceFacts, ActivityRetirement, ActivitySlot, ActivityCancelResult};
        use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
        let center = ActivityCenter::new();
        let active = center.start(ActivityOwner::Table, ActivitySlot::Primary, ActivityIncarnation::new(1), ActivityOperation::ParseTable).unwrap();
        let done = center.start(ActivityOwner::Xml, ActivitySlot::Primary, ActivityIncarnation::new(2), ActivityOperation::ParseXml).unwrap();
        active.set_resources(ActivityResourceFacts { owner_accounted_bytes: Some(42), ..Default::default() });
        let calls = Arc::new(AtomicUsize::new(0));
        let count = calls.clone();
        active.set_cancel_handler(move || { count.fetch_add(1, Ordering::SeqCst); });
        done.finish(ActivityOutcome::Completed, None, ActivityRetirement::Confirmed);
        let snapshot = center.snapshot();
        assert_eq!(snapshot.rows.len(), 2);
        assert!(snapshot.rows.iter().any(|row| super::matches_filter(row, "table")));
        assert!(snapshot.rows.iter().any(|row| super::matches_filter(row, "xml")));
        let diagnostics = super::sanitized_diagnostics(&snapshot);
        assert!(diagnostics.contains("Table utility"));
        assert!(diagnostics.contains("XML toolkit"));
        assert!(super::owner_available(ActivityOwner::Screenshot));
        center.clear_terminal_history();
        let remaining = center.snapshot().rows;
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].key, active.key());
        assert_eq!(super::cancel_exact_hash(&center, &snapshot.rows, done.key(), None), ActivityCancelResult::Stale);
        assert_eq!(super::cancel_exact_hash(&center, &remaining, active.key(), None), ActivityCancelResult::Requested);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn stock_activity_route_is_exact_and_search_capability_gated() {
        let action = ActivityPlugin.search("activity").remove(0);
        assert!(matches!(parse_action(&action), Ok(Command::Dialog(DialogCommand::Activity))));
        assert!(provider_is_current("activity", &action, None, None));
        assert!(!provider_is_current("activity more", &action, None, None));
        let disabled = HashMap::from([("activity".to_owned(), Vec::new())]);
        assert!(!provider_is_current("activity", &action, None, Some(&disabled)));
        assert!(!provider_is_current("activity", &action, Some(&HashSet::new()), None));
        let mut forged = action.clone(); forged.args = Some("private".into());
        assert!(!provider_is_current("activity", &forged, None, None));
    }

    #[test]
    fn refresh_requires_live_visible_exact_mount() {
        assert!(refresh_is_current(true, true, true, true, 4, 4));
        assert!(!refresh_is_current(false, true, true, true, 4, 4));
        assert!(!refresh_is_current(true, false, true, true, 4, 4));
        assert!(!refresh_is_current(true, true, false, true, 4, 4));
        assert!(!refresh_is_current(true, true, true, false, 4, 4));
        assert!(!refresh_is_current(true, true, true, true, 4, 5));
    }

    #[test]
    fn activity_row_and_label_ids_are_stable_and_distinct_per_operation() {
        let first = row_element_ids(1);
        let second = row_element_ids(2);
        assert_eq!(first, row_element_ids(1));
        assert_ne!(first.0, first.1);
        assert_ne!(first.0, second.0);
        assert_ne!(first.1, second.1);
        assert_ne!(first.0, second.1);
    }

    #[test]
    fn cancel_targets_only_current_hash_key_and_rechecks_shared_lifecycle() {
        use multi_launcher::activity::{ActivityCancelResult, ActivityCenter, ActivityIncarnation, ActivityOperation, ActivityOutcome, ActivityOwner, ActivityRetirement, ActivitySlot};
        use std::sync::{Arc, atomic::{AtomicUsize, Ordering}};
        let center = ActivityCenter::new();
        let calls = Arc::new(AtomicUsize::new(0));
        let old = center.start(ActivityOwner::Hash, ActivitySlot::Primary, ActivityIncarnation::new(21), ActivityOperation::CalculateHash).unwrap();
        let old_calls = calls.clone();
        old.set_cancel_handler(move || { old_calls.fetch_add(1, Ordering::SeqCst); });
        let old_rows = center.snapshot().rows;
        let current = center.start(ActivityOwner::Hash, ActivitySlot::Primary, ActivityIncarnation::new(22), ActivityOperation::CalculateHash).unwrap();
        let current_calls = calls.clone();
        current.set_cancel_handler(move || { current_calls.fetch_add(1, Ordering::SeqCst); });
        assert_eq!(cancel_exact_hash(&center, &old_rows, old.key(), Some(22)), ActivityCancelResult::Stale);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        let rows = center.snapshot().rows;
        assert_eq!(cancel_exact_hash(&center, &rows, current.key(), Some(22)), ActivityCancelResult::Requested);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(cancel_exact_hash(&center, &rows, current.key(), Some(22)), ActivityCancelResult::Stale);
        let cancelling = center.snapshot().rows;
        assert!(!eligible_cancel(cancelling.iter().find(|row| row.key == current.key()).unwrap(), current.key(), Some(22)));
        current.finish(ActivityOutcome::Cancelled, None, ActivityRetirement::Confirmed);
        assert_eq!(cancel_exact_hash(&center, &rows, current.key(), Some(22)), ActivityCancelResult::Stale);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }
}
