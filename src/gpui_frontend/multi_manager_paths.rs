//! Retained checked MultiManager source-path editor.
use super::*;
use super::note_editor::number_drag::{NumberDrag, Precision, number_drag_area};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::input::{NumberInput, NumberInputEvent, StepAction};
use multi_launcher::settings::{
    MultiManagerDiagnostics, MultiManagerPaths, MultiManagerPathsError, MultiManagerPathsSnapshot,
};

pub(super) const WAIT: &str = "Save or Cancel MultiManager settings before closing.";
pub(super) const WORKSPACE_BLOCKED_STATUS: &str =
    "Save or Cancel MultiManager paths before opening a workspace; relaunch if reconciliation is required.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum WorkspaceRetirement {
    Retired,
    Blocked,
    BlockedWithEditorStatus,
}
const TITLE_HEIGHT: f32 = 42.0;
const MIN_HOTKEY_POLL_MS: u64 = 10;
const MAX_HOTKEY_POLL_MS: u64 = 5000;
pub(super) const FLOATING_KEY: floating_workspace::FloatingWindowKey =
    floating_workspace::FloatingWindowKey::MultiManagerPaths;
pub(super) const FLOATING_MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 340.0,
    height: 220.0,
};
pub(super) const FLOATING_DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 340.0,
    height: 420.0,
};

fn can_retire_for_workspace(
    open: bool,
    load_scheduled: bool,
    pending: bool,
    uncertain: bool,
    dirty: bool,
) -> bool {
    !open || (!load_scheduled && !pending && !uncertain && !dirty)
}

fn hotkey_poll_readout(value: u64) -> u64 {
    value.clamp(MIN_HOTKEY_POLL_MS, MAX_HOTKEY_POLL_MS)
}

fn parse_hotkey_poll_value(value: &str) -> Option<u64> {
    value
        .trim()
        .parse::<i128>()
        .ok()
        .map(|value| {
            value
                .clamp(
                    i128::from(MIN_HOTKEY_POLL_MS),
                    i128::from(MAX_HOTKEY_POLL_MS),
                ) as u64
        })
}

fn hotkey_poll_value_for_save(value: &str, baseline: u64, edited: bool) -> Option<u64> {
    if !edited {
        return Some(hotkey_poll_readout(baseline));
    }
    parse_hotkey_poll_value(value)
}

fn hotkey_poll_is_dirty(value: &str, baseline: u64, edited: bool) -> bool {
    edited && hotkey_poll_value_for_save(value, baseline, true) != Some(baseline)
}

pub(super) struct PathsView {
    pub open: bool,
    collapsed: bool,
    pending: bool,
    load_scheduled: bool,
    uncertain: bool,
    root: WeakEntity<RootWindow>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    native: NativeWindow,
    visibility: RootVisibility,
    focus: FocusHandle,
    collapse_focus: FocusHandle,
    title_close_focus: FocusHandle,
    resize_focus: FocusHandle,
    auto_focus: FocusHandle,
    capture_focus: FocusHandle,
    save_focus: FocusHandle,
    body_scroll: ScrollHandle,
    auto_reconnect_on_load: bool,
    ignore_launcher_capture: bool,
    runtime_enabled: bool,
    auto_save: bool,
    save_on_exit: bool,
    hide_launcher_before_toggle: bool,
    diagnostics: MultiManagerDiagnostics,
    revision: u64,
    workspace: Entity<InputState>,
    bindings: Entity<InputState>,
    hotkey_poll: Entity<InputState>,
    hotkey_poll_edited: bool,
    hotkey_poll_drag: Option<NumberDrag>,
    _subscriptions: Vec<Subscription>,
    baseline: Option<MultiManagerPathsSnapshot>,
    status: Option<String>,
    attempt: u64,
    lease: Option<Arc<AtomicBool>>,
    blur: Option<Subscription>,
    active: Option<Subscription>,
}
impl PathsView {
    fn new(
        root: WeakEntity<RootWindow>,
        native: NativeWindow,
        visibility: RootVisibility,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let workspace = cx.new(|cx| InputState::new(window, cx).placeholder("Workspaces path"));
        let bindings = cx.new(|cx| InputState::new(window, cx).placeholder("Bindings path"));
        let hotkey_poll = cx.new(|cx| InputState::new(window, cx));
        let mut subscriptions: Vec<_> = [&workspace, &bindings, &hotkey_poll]
            .into_iter()
            .map(|input| {
                let is_poll_input = input == &hotkey_poll;
                cx.subscribe_in(input, window, move |view: &mut Self, source, event: &InputEvent, window, cx| {
                    match event {
                        InputEvent::Change => {
                            if is_poll_input {
                                view.hotkey_poll_edited = true;
                                view.status = None;
                            }
                            view.revision = view.revision.wrapping_add(1);
                            cx.notify();
                        }
                        InputEvent::PressEnter { .. } if is_poll_input => {
                            if !view.hotkey_poll_control_current(source, window)
                                || !view.hotkey_poll_editable(window, cx)
                            {
                                return;
                            }
                            match parse_hotkey_poll_value(&source.read(cx).value()) {
                                Some(value) => {
                                    view.status = None;
                                    view.set_hotkey_poll(source, value, window, cx);
                                }
                                None => {
                                    view.status = Some("Hotkey poll interval must be a number.".into());
                                }
                            }
                            view.focus.focus(window, cx);
                            cx.notify();
                        }
                        _ => {}
                    }
                })
            })
            .collect();
        let hotkey_poll = hotkey_poll.clone();
        let poll_steps = cx.subscribe_in(&hotkey_poll, window, |view: &mut Self, source, event: &NumberInputEvent, window, cx| {
            let NumberInputEvent::Step(step) = event;
            if !view.hotkey_poll_control_current(source, window)
                || !view.hotkey_poll_editable(window, cx)
            {
                return;
            }
            let current = parse_hotkey_poll_value(&source.read(cx).value())
                .unwrap_or_else(|| view.baseline.as_ref()
                    .map(|baseline| hotkey_poll_readout(baseline.hotkey_poll_ms))
                    .unwrap_or(MIN_HOTKEY_POLL_MS));
            let next = match step {
                StepAction::Increment => current.saturating_add(1),
                StepAction::Decrement => current.saturating_sub(1),
            }.clamp(MIN_HOTKEY_POLL_MS, MAX_HOTKEY_POLL_MS);
            view.set_hotkey_poll(source, next, window, cx);
        });
        subscriptions.push(poll_steps);
        Self {
            open: true,
            pending: false,
            load_scheduled: false,
            uncertain: false,
            root,
            owner,
            mount,
            host: window.window_handle(),
            native,
            visibility,
            focus: cx.focus_handle(),
            collapsed: false,
            collapse_focus: cx.focus_handle(),
            title_close_focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            auto_focus: cx.focus_handle(),
            capture_focus: cx.focus_handle(),
            save_focus: cx.focus_handle(),
            body_scroll: ScrollHandle::new(),
            auto_reconnect_on_load: true,
            ignore_launcher_capture: true,
            runtime_enabled: true,
            auto_save: true,
            save_on_exit: true,
            hide_launcher_before_toggle: false,
            diagnostics: MultiManagerDiagnostics::default(),
            revision: 0,
            workspace,
            bindings,
            hotkey_poll,
            hotkey_poll_edited: false,
            hotkey_poll_drag: None,
            _subscriptions: subscriptions,
            baseline: None,
            status: None,
            attempt: 0,
            lease: None,
            blur: None,
            active: None,
        }
    }
    fn draft(&self, cx: &App) -> MultiManagerPaths {
        MultiManagerPaths {
            workspaces: self.workspace.read(cx).value().to_string(),
            bindings: self.bindings.read(cx).value().to_string(),
        }
    }
    fn dirty(&self, cx: &App) -> bool {
        self.baseline.as_ref().is_some_and(|baseline| {
            baseline.paths != self.draft(cx)
                || baseline.auto_reconnect_on_load != self.auto_reconnect_on_load
                || baseline.ignore_launcher_capture != self.ignore_launcher_capture
                || baseline.runtime_enabled != self.runtime_enabled
                || baseline.auto_save != self.auto_save
                || baseline.save_on_exit != self.save_on_exit
                || baseline.hide_launcher_before_toggle != self.hide_launcher_before_toggle
                || baseline.diagnostics != self.diagnostics
                || hotkey_poll_is_dirty(
                    &self.hotkey_poll.read(cx).value(),
                    baseline.hotkey_poll_ms,
                    self.hotkey_poll_edited,
                )
        })
    }
    pub(super) fn blocks_close(&self, cx: &App) -> bool {
        self.open
            && (self.load_scheduled || self.pending || (!self.uncertain && self.dirty(cx)))
    }
    pub(super) fn retire_for_workspace(
        &mut self,
        cx: &mut Context<Self>,
    ) -> WorkspaceRetirement {
        let dirty = self.dirty(cx);
        if !can_retire_for_workspace(
            self.open,
            self.load_scheduled,
            self.pending,
            self.uncertain,
            dirty,
        ) {
            if self.open
                && !self.collapsed
                && !self.load_scheduled
                && !self.pending
                && !self.uncertain
                && dirty
            {
                self.status = Some(WORKSPACE_BLOCKED_STATUS.into());
                self.body_scroll.scroll_to_bottom();
                cx.notify();
                return WorkspaceRetirement::BlockedWithEditorStatus;
            }
            return WorkspaceRetirement::Blocked;
        }
        self.open = false;
        self.load_scheduled = false;
        self.hotkey_poll_drag = None;
        self.owner.retire();
        WorkspaceRetirement::Retired
    }
    pub(super) fn revoke(&mut self) {
        self.hotkey_poll_drag = None;
        if let Some(lease) = &self.lease {
            lease.store(false, Ordering::Release);
        }
    }
    pub(super) fn floating_mount_identity(&self) -> floating_workspace::MountIdentity {
        floating_workspace::MountIdentity {
            generation: self.mount.generation(),
            session_epoch: self.mount.owner_identity(),
        }
    }
    pub(super) fn floating_mount_is_current(
        &self,
        mount: floating_workspace::MountIdentity,
    ) -> bool {
        self.open && self.mount.is_current() && self.floating_mount_identity() == mount
    }
    pub(super) fn owns_floating_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
            || self.workspace.focus_handle(cx).is_focused(window)
            || self.bindings.focus_handle(cx).is_focused(window)
            || self.hotkey_poll.focus_handle(cx).is_focused(window)
            || self.auto_focus.is_focused(window)
            || self.capture_focus.is_focused(window)
            || self.save_focus.is_focused(window)
            || self.collapse_focus.is_focused(window)
            || self.title_close_focus.is_focused(window)
            || self.resize_focus.is_focused(window)
    }
    pub(super) fn pane_focus_handle(&self) -> FocusHandle {
        self.focus.clone()
    }
    pub(super) fn resize_focus_handle(&self) -> FocusHandle {
        self.resize_focus.clone()
    }
    pub(super) fn resize_handle_is_focused(&self, window: &Window) -> bool {
        self.resize_focus.is_focused(window)
    }
    pub(super) fn focus_resize_handle(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.resize_focus.focus(window, cx);
    }
    pub(super) fn focus_content(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.workspace.focus_handle(cx).focus(window, cx);
    }
    pub(super) fn ensure_floating_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_floating_focus(window, cx) {
            self.focus_content(window, cx);
        }
    }
    fn collapse_button(
        &self,
        mount: floating_workspace::MountIdentity,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new("multi-manager-paths-window-collapse")
            .label(if self.collapsed { "▶" } else { "▼" })
            .accessibility_label(if self.collapsed {
                "Expand MultiManager Settings"
            } else {
                "Collapse MultiManager Settings"
            })
            .small()
            .ghost()
            .w(px(28.0))
            .px_0()
            .track_focus(&self.collapse_focus)
            .tab_stop(true)
            .disabled(self.pending || self.load_scheduled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if !view.pending
                    && !view.load_scheduled
                    && view.floating_mount_is_current(mount)
                    && view.current(window, cx)
                {
                    view.collapsed = !view.collapsed;
                    view.collapse_focus.focus(window, cx);
                    cx.notify();
                }
            }))
    }
    fn floating_close_button(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        Button::new("multi-manager-paths-window-close")
            .label("×")
            .accessibility_label("Close MultiManager Settings")
            .tooltip("Close")
            .small()
            .ghost()
            .w(px(28.0))
            .px_0()
            .text_size(px(18.0))
            .disabled(self.pending)
            .track_focus(&self.title_close_focus)
            .tab_index(0)
            .on_click(cx.listener(move |view, _, window, cx| {
                if key == FLOATING_KEY && view.floating_mount_is_current(mount) {
                    view.cancel(window, cx);
                }
            }))
            .into_any_element()
    }
    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.open
            && self.mount.is_current()
            && self.host.window_id() == window.window_handle().window_id()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && self.owns_floating_focus(window, cx)
            && current_foreground_identity() == Some(self.native.identity)
            && json_utility::native_host_current(
                &self.visibility,
                self.visibility.request_revision.load(Ordering::Acquire),
                Some(self.native),
                false,
            )
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                !root.restart_admission.is_fenced()
                    && root.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            })
    }
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.load_scheduled = false;
        if !self.open || self.pending {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let (receiver, permit) = {
            let root = root.read(cx);
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            match root
                .settings_save_workers
                .begin_multi_manager_paths_read(root.settings_path.clone())
            {
                Ok(rx) => (rx, permit),
                Err(error) => {
                    self.status = Some(error);
                    cx.notify();
                    return;
                }
            }
        };
        self.pending = true;
        self.status = Some("Reading MultiManager paths…".into());
        let mount = self.mount.clone();
        let host = self.host;
        let task = cx
            .background_executor()
            .spawn(async move { receiver.recv() });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else {
                return;
            };
            let fallback = mount.clone();
            let delivered = update_kit_window_content(host, &view, cx, |view, window, cx| {
                if !mount.is_current() || !mount.matches(&view.mount) || !view.pending {
                    return;
                }
                view.pending = false;
                match result {
                    Ok(Ok(snapshot)) => {
                        view.workspace.update(cx, |input, cx| {
                            input.set_value(snapshot.paths.workspaces.clone(), window, cx)
                        });
                        view.bindings.update(cx, |input, cx| {
                            input.set_value(snapshot.paths.bindings.clone(), window, cx)
                        });
                        // Closing the form preserves live preferences. The snapshot still guards Save.
                        if let Some(root) = view.root.upgrade() {
                            let settings = &root.read(cx).search_catalog.multi_manager_settings;
                            view.runtime_enabled = settings.enabled;
                            view.auto_reconnect_on_load = settings.auto_reconnect_on_load;
                            view.ignore_launcher_capture = settings.ignore_launcher_window_on_capture;
                            view.auto_save = settings.auto_save;
                            view.save_on_exit = settings.save_on_exit;
                        } else {
                            view.runtime_enabled = snapshot.runtime_enabled;
                            view.auto_reconnect_on_load = snapshot.auto_reconnect_on_load;
                            view.ignore_launcher_capture = snapshot.ignore_launcher_capture;
                            view.auto_save = snapshot.auto_save;
                            view.save_on_exit = snapshot.save_on_exit;
                        }
                        view.hide_launcher_before_toggle = snapshot.hide_launcher_before_toggle;
                        view.diagnostics = snapshot.diagnostics;
                        view.hotkey_poll.update(cx, |input, cx| {
                            input.set_value(hotkey_poll_readout(snapshot.hotkey_poll_ms).to_string(), window, cx);
                        });
                        view.hotkey_poll_edited = false;
                        view.hotkey_poll_drag = None;
                        view.revision = view.revision.wrapping_add(1);
                        view.baseline = Some(snapshot);
                        view.status = None;
                    }
                    Ok(Err(error)) => view.status = Some(error.to_string()),
                    Err(error) => view.status = Some(error.to_string()),
                }
                view.clear_wait(cx);
                cx.notify();
            });
            if delivered.is_err() {
                let _ = view.update(cx, |view, cx| {
                    if fallback.is_current() && fallback.matches(&view.mount) && view.pending {
                        view.pending = false;
                        view.status =
                            Some("Could not deliver the paths read; reopen the editor.".into());
                        view.clear_wait(cx);
                        cx.notify();
                    }
                });
            }
        })
        .detach();
        let _ = window;
        cx.notify();
    }
    fn clear_wait(&self, cx: &mut Context<Self>) {
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                if matches!(
                    root.restart_status.as_deref(),
                    Some(WAIT) | Some(multi_manager::WAIT)
                ) {
                    root.restart_status = None;
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || !self.current(window, cx) {
            return;
        }
        let owns_focus = self.owns_floating_focus(window, cx);
        let pane_focus = self.focus.clone();
        let workspace_focus = self.workspace.focus_handle(cx);
        let bindings_focus = self.bindings.focus_handle(cx);
        let poll_focus = self.hotkey_poll.focus_handle(cx);
        let auto_focus = self.auto_focus.clone();
        let capture_focus = self.capture_focus.clone();
        let save_focus = self.save_focus.clone();
        let close_focus = self.title_close_focus.clone();
        let collapse_focus = self.collapse_focus.clone();
        let resize_focus = self.resize_focus.clone();
        let receipt = self.mount.clone();
        let native = self.native;
        let visibility = self.visibility.clone();
        let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
        let entity = cx.entity_id();
        self.open = false;
        self.load_scheduled = false;
        self.hotkey_poll_drag = None;
        self.owner.retire();
        self.clear_wait(cx);
        let root = self.root.clone();
        window.defer(cx, move |window, cx| {
            let _ = root.update(cx, |root, cx| {
                let closed = root.multi_manager_paths.as_ref().is_some_and(|view| {
                    view.entity_id() == entity
                        && !view.read(cx).open
                        && receipt.matches(&view.read(cx).mount)
                });
                if !closed {
                    return;
                }
                root.floating_workspace.unmount(FLOATING_KEY);
                let focus_still_owned = window.focused(cx).is_none_or(|current| {
                    pane_focus.contains(&current, window)
                        || workspace_focus.contains(&current, window)
                        || bindings_focus.contains(&current, window)
                        || poll_focus.contains(&current, window)
                        || auto_focus.contains(&current, window)
                        || capture_focus.contains(&current, window)
                        || save_focus.contains(&current, window)
                        || collapse_focus.contains(&current, window)
                        || close_focus.contains(&current, window)
                        || resize_focus.contains(&current, window)
                });
                if owns_focus
                    && focus_still_owned
                    && root.root_window.is_some_and(|host| {
                        host.window_id() == window.window_handle().window_id()
                    })
                    && root.native_window == Some(native)
                    && window.is_window_active()
                    && !window.has_active_dialog(cx)
                    && current_foreground_identity() == Some(native.identity)
                    && json_utility::native_host_current(
                        &visibility,
                        visibility_revision,
                        Some(native),
                        false,
                    )
                {
                    root.query.focus_handle(cx).focus(window, cx);
                }
                cx.notify();
            });
        });
        cx.notify();
    }
    pub(super) fn handle_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        if !self.current(window, cx) {
            return false;
        }
        if !held {
            self.cancel(window, cx);
        }
        true
    }
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.uncertain || !self.current(window, cx) {
            return;
        }
        let Some(baseline) = self.baseline.clone() else {
            return;
        };
        self.body_scroll.scroll_to_bottom();
        let Some(hotkey_poll_ms) = hotkey_poll_value_for_save(
            &self.hotkey_poll.read(cx).value(),
            baseline.hotkey_poll_ms,
            self.hotkey_poll_edited,
        ) else {
            self.status = Some("Hotkey poll interval must be a number.".into());
            cx.notify();
            return;
        };
        if self.hotkey_poll_edited {
            let value = hotkey_poll_ms.to_string();
            self.hotkey_poll
                .update(cx, |input, cx| input.set_value(value, window, cx));
        }
        let desired = self.draft(cx);
        let auto_reconnect_on_load = self.auto_reconnect_on_load;
        let ignore_launcher_capture = self.ignore_launcher_capture;
        let runtime_enabled = self.runtime_enabled;
        let auto_save = self.auto_save;
        let save_on_exit = self.save_on_exit;
        let hide_launcher_before_toggle = self.hide_launcher_before_toggle;
        let diagnostics = self.diagnostics;
        let paths_changed = baseline.paths != desired;
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let Some(focus) = window.focused(cx) else {
            return;
        };
        let (permit, workers, path, admission) = {
            let root = root.read(cx);
            if paths_changed && (root
                .multi_manager_view
                .as_ref()
                .is_some_and(|view| view.read(cx).open || view.read(cx).blocks_close())
                || root.multi_manager_workspace_draft.as_ref().is_some_and(|owner| owner.read(cx).blocks_close()))
            {
                self.status =
                    Some("Close the MultiManager workspace before changing paths.".into());
                cx.notify();
                return;
            }
            let Some(permit) = root.restart_admission.admit() else {
                return;
            };
            (
                permit,
                root.settings_save_workers.clone(),
                root.settings_path.clone(),
                root.restart_admission.clone(),
            )
        };
        let lease = Arc::new(AtomicBool::new(true));
        let flag = lease.clone();
        self.blur = Some(cx.on_blur(&focus, window, move |_, _, _| {
            flag.store(false, Ordering::Release)
        }));
        let flag = lease.clone();
        self.active = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                flag.store(false, Ordering::Release);
            }
        }));
        self.lease = Some(lease.clone());
        self.pending = true;
        self.attempt = self.attempt.wrapping_add(1);
        let attempt = self.attempt;
        let mount = self.mount.clone();
        let native = self.native;
        let visibility = self.visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let root = self.root.clone();
        let host = self.host;
        let weak = cx.entity().downgrade();
        window.defer(cx, move |window, cx| { let _ = weak.update(cx, |view, cx| {
            let allowed = view.pending
                && view.attempt == attempt
                && mount.is_current()
                && mount.matches(&view.mount)
                && view.baseline.as_ref() == Some(&baseline)
                && view.draft(cx) == desired
                && view.auto_reconnect_on_load == auto_reconnect_on_load
                && view.ignore_launcher_capture == ignore_launcher_capture
                && view.runtime_enabled == runtime_enabled
                && view.auto_save == auto_save
                && view.save_on_exit == save_on_exit
                && view.hide_launcher_before_toggle == hide_launcher_before_toggle
                && view.diagnostics == diagnostics
                && hotkey_poll_value_for_save(
                    &view.hotkey_poll.read(cx).value(),
                    baseline.hotkey_poll_ms,
                    view.hotkey_poll_edited,
                ) == Some(hotkey_poll_ms)
                && lease.load(Ordering::Acquire)
                && focus.is_focused(window)
                && view.current(window, cx)
                && view.visibility.request_revision.load(Ordering::Acquire) == revision;
            if !allowed { view.pending = false; view.lease = None; view.blur = None; view.active = None; view.status = Some("Save was superseded; try again.".into()); view.clear_wait(cx); cx.notify(); return; }
            let worker_mount = mount.clone(); let worker_lease = lease.clone(); let worker_visibility = visibility.clone();
            let current: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(move || worker_mount.is_current() && worker_lease.load(Ordering::Acquire) && !admission.is_fenced() && current_foreground_identity() == Some(native.identity) && json_utility::native_host_current(&worker_visibility, revision, Some(native), false));
            let (receiver, token) = match workers.begin_multi_manager_settings_save(path.clone(), baseline.clone(), desired.clone(), auto_reconnect_on_load, ignore_launcher_capture, runtime_enabled, hotkey_poll_ms, auto_save, save_on_exit, hide_launcher_before_toggle, diagnostics, current) { Ok(v) => v, Err(error) => { view.pending = false; view.lease = None; view.blur = None; view.active = None; view.status = Some(error); view.clear_wait(cx); cx.notify(); return; } };
            let task = cx.background_executor().spawn(async move { receiver.recv() });
            cx.spawn(async move |weak, cx| { let _permit = permit; let result = task.await; workers.acknowledge_boolean_preference_save(token.id()); let Some(entity) = weak.upgrade() else { return; };
                let fallback = mount.clone();
                let delivered = update_kit_window_content(host, &entity, cx, |view, _, cx| {
                    if !mount.is_current() || !mount.matches(&view.mount) || !view.pending || view.attempt != attempt { return; }
                    view.pending = false; view.lease = None; view.blur = None; view.active = None;
                    match result {
                        Ok(Ok(ack)) if ack.snapshot.paths == desired && ack.snapshot.auto_reconnect_on_load == auto_reconnect_on_load && ack.snapshot.ignore_launcher_capture == ignore_launcher_capture && ack.snapshot.runtime_enabled == runtime_enabled && ack.snapshot.hotkey_poll_ms == hotkey_poll_ms && ack.snapshot.auto_save == auto_save && ack.snapshot.save_on_exit == save_on_exit && ack.snapshot.hide_launcher_before_toggle == hide_launcher_before_toggle && ack.snapshot.diagnostics == diagnostics => {
                            let adopted = root.update(cx, |root, cx| {
                                if root.settings_path != path || !root.multi_manager_paths.as_ref().is_some_and(|v| v.entity_id() == entity.entity_id()) || (paths_changed && (root.multi_manager_view.as_ref().is_some_and(|v| v.read(cx).open || v.read(cx).blocks_close()) || root.multi_manager_workspace_draft.as_ref().is_some_and(|owner| owner.read(cx).blocks_close()))) { return false; }
                                if paths_changed {
                                    root.multi_manager_auto.retire();
                                    root.search_catalog.multi_manager_settings.workspaces_path = desired.workspaces.clone();
                                    root.search_catalog.multi_manager_settings.bindings_path = desired.bindings.clone();
                                    root.multi_manager_view = None;
                                    root.multi_manager_workspace_draft = None;
                                }
                                root.search_catalog.multi_manager_settings.auto_reconnect_on_load = auto_reconnect_on_load;
                                root.search_catalog.multi_manager_settings.ignore_launcher_window_on_capture = ignore_launcher_capture;
                                root.search_catalog.multi_manager_settings.enabled = runtime_enabled;
                                root.search_catalog.multi_manager_settings.auto_save = auto_save;
                                root.search_catalog.multi_manager_settings.save_on_exit = save_on_exit;
                                root.search_catalog.multi_manager_settings.hide_launcher_before_toggle = hide_launcher_before_toggle;
                                root.search_catalog.multi_manager_settings.developer_debugging = diagnostics.developer_debugging;
                                root.search_catalog.multi_manager_settings.show_force_recapture_prompt = diagnostics.show_force_recapture_prompt;
                                root.search_catalog.multi_manager_settings.hotkey_poll_ms = hotkey_poll_ms;
                                root.configure_multi_manager_hotkeys();
                                cx.notify(); true
                            }).unwrap_or(false);
                            if adopted { view.baseline = Some(ack.snapshot); view.hotkey_poll_edited = false; view.revision = view.revision.wrapping_add(1); view.status = Some("MultiManager settings saved.".into()); } else { view.uncertain = true; view.status = Some("Settings saved; close and relaunch to apply them.".into()); }
                        }
                        Ok(Err(MultiManagerPathsError::CommittedUnverified(error))) => { view.uncertain = true; view.status = Some(format!("MultiManager settings may have been saved: {error}. Cancel and relaunch.")); }
                        Ok(Err(error)) => view.status = Some(error.to_string()),
                        Ok(Ok(_)) | Err(_) => { view.uncertain = true; view.status = Some("Save acknowledgement is uncertain. Cancel and relaunch.".into()); }
                    }
                    if view.uncertain && paths_changed { let _ = root.update(cx, |root, _| { root.multi_manager_auto.retire(); root.multi_manager_paths_uncertain = true; }); }
                    view.body_scroll.scroll_to_bottom();
                    view.clear_wait(cx); cx.notify();
                });
                if delivered.is_err() { let _ = entity.update(cx, |view, cx| { if fallback.is_current() && fallback.matches(&view.mount) && view.pending && view.attempt == attempt { view.pending = false; view.uncertain = true; view.lease = None; view.blur = None; view.active = None; view.status = Some("MultiManager settings settled after window delivery failed. Cancel and relaunch to reconcile.".into()); if paths_changed { let _ = view.root.update(cx, |root, _| { root.multi_manager_auto.retire(); root.multi_manager_paths_uncertain = true; }); } view.clear_wait(cx); cx.notify(); } }); }
            }).detach();
        }); });
        cx.notify();
    }
}
impl PathsView {
    #[inline(never)]
    fn capture_preference(&self, window: &Window, cx: &mut Context<Self>) -> Checkbox {
        let mount = self.mount.clone();
        let revision = self.revision;
        let weak = cx.weak_entity();
        let checked = self.ignore_launcher_capture;
        let label = "Ignore launcher window on capture";
        Checkbox::new("mm-ignore-launcher-capture")
            .checked(checked)
            .disabled(self.pending || self.uncertain || self.baseline.is_none())
            .accessibility_label(label)
            .track_focus(&self.capture_focus)
            .on_change(move |state, _, window, app| {
                let _ = weak.update(app, |view, cx| {
                    if !mount.is_current() || !mount.matches(&view.mount)
                        || view.revision != revision || view.pending || view.uncertain
                        || view.baseline.is_none() || !view.current(window, cx)
                    {
                        return;
                    }
                    let checked = state == CheckboxState::Checked;
                    let Some(root) = view.root.upgrade() else { return; };
                    root.update(cx, |root, cx| {
                        root.search_catalog.multi_manager_settings.ignore_launcher_window_on_capture = checked;
                        cx.notify();
                    });
                    view.ignore_launcher_capture = checked;
                    view.revision = view.revision.wrapping_add(1);
                    cx.notify();
                });
            })
            .child(settings_preference_contents(label, checked, self.capture_focus.is_focused(window), appearance::current(cx).palette))
    }

    #[inline(never)]
    fn runtime_preference(&self, cx: &mut Context<Self>) -> Checkbox {
        let mount = self.mount.clone();
        let revision = self.revision;
        let weak = cx.weak_entity();
        let checked = self.runtime_enabled;
        let label = "Enabled";
        Checkbox::new("mm-runtime-enabled")
            .checked(checked)
            .disabled(self.pending || self.uncertain || self.baseline.is_none())
            .accessibility_label(label)
            .on_change(move |state, _, window, app| {
                let _ = weak.update(app, |view, cx| {
                    if !mount.is_current() || !mount.matches(&view.mount)
                        || view.revision != revision || view.pending || view.uncertain
                        || view.baseline.is_none() || !view.current(window, cx)
                    {
                        return;
                    }
                    let enabled = state == CheckboxState::Checked;
                    let Some(root) = view.root.upgrade() else { return; };
                    root.update(cx, |root, cx| {
                        root.search_catalog.multi_manager_settings.enabled = enabled;
                        root.configure_multi_manager_hotkeys();
                        cx.notify();
                    });
                    view.runtime_enabled = enabled;
                    view.revision = view.revision.wrapping_add(1);
                    cx.notify();
                });
            })
            .child(settings_preference_contents(label, checked, false, appearance::current(cx).palette))
    }
}

pub(super) fn preference_indicator(
    checked: bool,
    focused: bool,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> CheckboxIndicator {
    CheckboxIndicator::new().checked(checked).size(px(18.0))
        .rounded(px(3.0)).border_1()
        .border_color(appearance::to_hsla(if focused { palette.focus } else { palette.control_border }))
        .when(checked, |indicator| indicator.bg(appearance::to_hsla(palette.accent))
            .text_color(appearance::to_hsla(palette.primary_text)))
        .items_center().justify_center().child(if checked { "✓" } else { "" })
}

fn settings_preference_contents(
    label: &'static str,
    checked: bool,
    focused: bool,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Div {
    div().flex().items_center().gap_1().min_h(px(24.0))
        .child(preference_indicator(checked, focused, palette).size(px(16.0)))
        .child(Label::new(label).text_size(px(13.0)))
}

impl Render for PathsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let fields = self.render_fields(window, cx).child(self.footer(cx));
        div().flex().flex_col().flex_1().min_h(px(0.0)).min_w(px(0.0))
            .child(div().id("multi-manager-paths-floating-body-scroll")
                .flex().flex_col().flex_1().min_h(px(0.0)).min_w(px(0.0))
                .overflow_y_scroll().track_scroll(&self.body_scroll).child(fields)
                .vertical_scrollbar(&self.body_scroll))
    }
}

impl PathsView {
    fn set_auto_save(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.auto_save = checked;
        if let Some(root) = self.root.upgrade() {
            root.update(cx, |root, cx| {
                root.search_catalog.multi_manager_settings.auto_save = checked;
                if let Some(workspace) = &root.multi_manager_view {
                    workspace.update(cx, |view, _| view.auto_save = checked);
                }
                cx.notify();
            });
        }
    }

    fn set_save_on_exit(&mut self, checked: bool, cx: &mut Context<Self>) {
        self.save_on_exit = checked;
        if let Some(root) = self.root.upgrade() {
            root.update(cx, |root, cx| {
                root.search_catalog.multi_manager_settings.save_on_exit = checked;
                cx.notify();
            });
        }
    }

    fn hotkey_poll_control_current(&self, input: &Entity<InputState>, window: &Window) -> bool {
        self.hotkey_poll == *input && self.host.window_id() == window.window_handle().window_id()
    }

    fn hotkey_poll_editable(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.pending
            && !self.uncertain
            && self.baseline.is_some()
            && self.current(window, cx)
    }

    fn set_hotkey_poll(
        &mut self,
        input: &Entity<InputState>,
        value: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.hotkey_poll_control_current(input, window) || !self.hotkey_poll_editable(window, cx) {
            return;
        }
        let value = value.clamp(MIN_HOTKEY_POLL_MS, MAX_HOTKEY_POLL_MS);
        let next = value.to_string();
        if input.read(cx).value() != next {
            self.hotkey_poll_edited = true;
            self.status = None;
            self.revision = self.revision.wrapping_add(1);
            input.update(cx, |input, cx| input.set_value(next, window, cx));
            cx.notify();
        }
    }

    #[inline(never)]
    fn render_hotkey_poll(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let input = self.hotkey_poll.clone();
        let poll_digits = input.read(cx).value().trim().len().clamp(2, 4);
        let poll_width = px(62.0 + poll_digits.saturating_sub(3) as f32 * 8.0);
        let owner = cx.entity().downgrade();
        let press_owner = owner.clone();
        let motion_owner = owner.clone();
        let release_owner = owner;
        let press_input = input.clone();
        let motion_input = input.clone();
        let release_input = input.clone();
        let mount = self.mount.clone();
        let motion_mount = mount.clone();
        let release_mount = mount.clone();
        let capture = number_drag_area(
            move |event, window, app| {
                let _ = press_owner.update(app, |view, cx| {
                    if !mount.is_current()
                        || !mount.matches(&view.mount)
                        || !view.hotkey_poll_control_current(&press_input, window)
                        || !view.hotkey_poll_editable(window, cx)
                        || press_input.focus_handle(cx).is_focused(window)
                    {
                        return;
                    }
                    let value = press_input.read(cx).value().trim().parse::<u64>()
                        .ok()
                        .or_else(|| view.baseline.as_ref().map(|baseline| {
                            hotkey_poll_readout(baseline.hotkey_poll_ms)
                        }))
                        .unwrap_or(MIN_HOTKEY_POLL_MS);
                    view.hotkey_poll_drag = Some(NumberDrag::new(
                        event.position,
                        value as f64,
                        1.0,
                        Precision::Whole,
                        MIN_HOTKEY_POLL_MS as f64..=MAX_HOTKEY_POLL_MS as f64,
                    ));
                    window.prevent_default();
                    cx.stop_propagation();
                });
            },
            move |event, inside, window, app| {
                let _ = motion_owner.update(app, |view, cx| {
                    if !view.hotkey_poll_control_current(&motion_input, window) {
                        return;
                    }
                    let admitted = event.pressed_button == Some(MouseButton::Left)
                        && motion_mount.is_current()
                        && motion_mount.matches(&view.mount)
                        && view.hotkey_poll_editable(window, cx);
                    if !admitted {
                        view.hotkey_poll_drag = None;
                        return;
                    }
                    let value = view.hotkey_poll_drag.as_mut().and_then(|drag| {
                        drag.update(
                            event.position,
                            inside,
                            event.modifiers.shift,
                            window.scale_factor(),
                        )
                    });
                    if let Some(value) = value {
                        view.set_hotkey_poll(&motion_input, value as u64, window, cx);
                    }
                });
            },
            move |event, inside, window, app| {
                let _ = release_owner.update(app, |view, cx| {
                    if !view.hotkey_poll_control_current(&release_input, window)
                        || !release_mount.is_current()
                        || !release_mount.matches(&view.mount)
                    {
                        return;
                    }
                    let Some(drag) = view.hotkey_poll_drag.take() else {
                        return;
                    };
                    if !view.hotkey_poll_editable(window, cx) {
                        return;
                    }
                    if drag.is_click(event.position, inside) {
                        release_input.focus_handle(cx).focus(window, cx);
                        release_input.update(cx, |input, cx| input.select_all(window, cx));
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                });
            },
        );
        let focused = input.focus_handle(cx).is_focused(window);
        div()
            .flex()
            .items_center()
            .gap(px(15.0))
            .child(Label::new("Hotkey poll interval").text_size(px(13.0)))
            .child(
                div()
                    .relative()
                    .w(poll_width)
                    .h(px(28.0))
                    .child(
                        NumberInput::new(&input)
                            .small()
                            .stepper(false)
                            .h(px(28.0))
                            .disabled(self.pending || self.uncertain || self.baseline.is_none())
                            .when(!focused, |input| input.suffix(Label::new("ms")))
                            .accessibility_label("Hotkey poll interval in milliseconds"),
                    )
                    .child(capture),
            )
    }

    fn save_preference(
        &self,
        id: &'static str,
        label: &'static str,
        checked: bool,
        set: fn(&mut Self, bool, &mut Context<Self>),
        cx: &mut Context<Self>,
    ) -> Checkbox {
        let mount = self.mount.clone();
        let revision = self.revision;
        let weak = cx.weak_entity();
        Checkbox::new(id)
            .checked(checked)
            .disabled(self.pending || self.uncertain || self.baseline.is_none())
            .accessibility_label(label)
            .on_change(move |state, _, window, app| {
                let _ = weak.update(app, |view, cx| {
                    if !mount.is_current() || !mount.matches(&view.mount)
                        || view.revision != revision || view.pending || view.uncertain
                        || view.baseline.is_none() || !view.current(window, cx)
                    {
                        return;
                    }
                    set(view, state == CheckboxState::Checked, cx);
                    view.revision = view.revision.wrapping_add(1);
                    cx.notify();
                });
            })
            .child(settings_preference_contents(label, checked, false, appearance::current(cx).palette))
    }

    #[inline(never)]
    fn render_fields(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let checkbox_mount = self.mount.clone();
        let revision = self.revision;
        let checked = self.auto_reconnect_on_load;
        let focused = self.auto_focus.is_focused(window);
        let palette = appearance::current(cx).palette;
        let weak = cx.entity().downgrade();
        div()
            .id("multi-manager-paths")
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_2()
            .w_full()
            .p_2()
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(Label::new("Settings").text_size(px(16.0)))
                    .child(
                        Label::new("Some changes apply immediately.")
                            .text_size(px(12.0))
                            .text_color(cx.theme().muted_foreground),
                    ),
            )
            .children(self.status.as_ref().filter(|_| self.baseline.is_none()).cloned().map(Label::new))
            .child(self.runtime_preference(cx))
            .child(Label::new("Workspace file path").text_size(px(13.0)))
            .child(
                div().w_full().max_w(px(280.0)).child(Input::new(&self.workspace).small()
                    .aria_label("Workspaces path")
                    .readonly(self.pending || self.uncertain || self.baseline.is_none())),
            )
            .child(Label::new("Bindings file path").text_size(px(13.0)))
            .child(
                div().w_full().max_w(px(280.0)).child(Input::new(&self.bindings).small()
                    .aria_label("Bindings path")
                    .readonly(self.pending || self.uncertain || self.baseline.is_none())),
            )
            .child(self.save_preference("mm-auto-save", "Auto-save", self.auto_save,
                Self::set_auto_save, cx))
            .child(self.save_preference("mm-save-on-exit", "Save on launcher exit", self.save_on_exit,
                Self::set_save_on_exit, cx))
            .child(self.save_preference("mm-force-recapture", "Show force recapture prompt",
                self.diagnostics.show_force_recapture_prompt,
                |view, checked, _| view.diagnostics.show_force_recapture_prompt = checked, cx))
            .child(self.save_preference("mm-developer-debugging", "Developer debugging",
                self.diagnostics.developer_debugging,
                |view, checked, _| view.diagnostics.developer_debugging = checked, cx))
            .child(self.render_hotkey_poll(window, cx))
            .child(
                Checkbox::new(SharedString::from(format!("mm-auto-reconnect-{:?}-{revision}", cx.entity_id())))
                    .checked(checked)
                    .disabled(self.pending || self.uncertain || self.baseline.is_none())
                    .accessibility_label("Auto-reconnect windows on load")
                    .track_focus(&self.auto_focus)
                    .on_change(move |state, _, window, app| {
                        let _ = weak.update(app, |view, cx| {
                            if !checkbox_mount.is_current() || !checkbox_mount.matches(&view.mount)
                                || view.revision != revision || view.pending || view.uncertain
                                || view.baseline.is_none() || !view.current(window, cx) { return; }
                            let checked = state == CheckboxState::Checked;
                            let Some(root) = view.root.upgrade() else { return; };
                            root.update(cx, |root, cx| {
                                root.search_catalog.multi_manager_settings.auto_reconnect_on_load = checked;
                                cx.notify();
                            });
                            view.auto_reconnect_on_load = checked;
                            view.revision = view.revision.wrapping_add(1);
                            cx.notify();
                        });
                    })
                    .child(settings_preference_contents("Auto-reconnect windows on load", checked, focused, palette)),
            )
            .child(self.capture_preference(window, cx))
            .child(self.save_preference(
                "mm-hide-before-toggle",
                "Hide launcher before toggle",
                self.hide_launcher_before_toggle,
                |view, checked, _| view.hide_launcher_before_toggle = checked,
                cx,
            ))
    }

    #[inline(never)]
    fn footer(&self, cx: &mut Context<Self>) -> Div {
        let save = self.mount.clone();
        let revision = self.revision;
        let border = appearance::to_hsla(appearance::current(cx).palette.control_border);
        div().flex().flex_col().items_start().gap_1().pt_1()
            .border_t_1().border_color(border)
            .child(
                Button::new(SharedString::from(format!("mm-paths-save-{:?}-{revision}", cx.entity_id())))
                    .label("Save MultiManager Settings")
                    .small()
                    .h(px(28.0))
                    .track_focus(&self.save_focus)
                    .tab_stop(true)
                    .disabled(self.pending || self.uncertain || self.baseline.is_none())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if save.is_current() && save.matches(&view.mount) && view.revision == revision {
                            view.save(window, cx);
                        }
                    })),
            )
            .children(
                self.status
                    .as_ref()
                    .filter(|_| self.baseline.is_some())
                    .cloned()
                    .map(|status| {
                        Label::new(status)
                            .w_full()
                            .min_w(px(0.0))
                            .whitespace_normal()
                    }),
            )
    }
}

impl RootWindow {
    pub(super) fn open_multi_manager_paths(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.plugin_membership_pending == Some(multi_launcher::settings::PluginMembershipTarget::MultiManager)
            || self.plugin_membership_uncertain
            || self.enabled_plugins.as_ref().is_some_and(|enabled| !enabled.contains("MultiManager"))
        {
            return;
        }
        if self.restart_admission.is_fenced()
            || self.multi_manager_paths_uncertain
            || window.has_active_dialog(cx)
            || !window.is_window_active()
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
            || self
                .multi_manager_view
                .as_ref()
                .is_some_and(|v| v.read(cx).open || v.read(cx).blocks_close())
        {
            self.launcher_search_error = Some("Close the MultiManager workspace before changing paths; relaunch if reconciliation is required.".into());
            cx.notify();
            return;
        }
        let Some(native) = self
            .native_window
            .filter(|n| current_foreground_identity() == Some(n.identity))
        else {
            return;
        };
        let view = if let Some(existing) = &self.multi_manager_paths {
            let existing = existing.clone();
            let host = window.window_handle();
            let visibility = self.root_visibility.clone();
            let (mount, load) = existing.update(cx, |view, _| {
                view.collapsed = false;
                if !view.open {
                    view.open = true;
                    view.mount = view.owner.attach();
                    view.host = host;
                    view.native = native;
                    view.visibility = visibility;
                    view.baseline = None;
                    view.status = None;
                    view.uncertain = false;
                    view.load_scheduled = false;
                    view.attempt = view.attempt.wrapping_add(1);
                }
                let load = view.baseline.is_none() && !view.pending && !view.load_scheduled;
                if load {
                    view.load_scheduled = true;
                }
                (view.mount.clone(), load)
            });
            self.floating_workspace.mount(FLOATING_KEY, mount_identity(&mount));
            self.seed_multi_manager_attached_size(FLOATING_KEY);
            self.raise_floating_workspace_window(FLOATING_KEY, mount_identity(&mount), window, cx);
            if load {
                window.defer(cx, move |window, cx| {
                    existing.update(cx, |view, cx| {
                        if view.open && mount.is_current() && mount.matches(&view.mount) {
                            view.load(window, cx);
                        }
                    });
                });
            }
            cx.notify();
            return;
        } else {
            let root = cx.entity().downgrade();
            let visibility = self.root_visibility.clone();
            let view = cx.new(|cx| PathsView::new(root, native, visibility, window, cx));
            self.multi_manager_paths = Some(view.clone());
            view.update(cx, |view, _| view.load_scheduled = true);
            view
        };
        let mount = view.read(cx).mount.clone();
        self.floating_workspace.mount(FLOATING_KEY, mount_identity(&mount));
        self.seed_multi_manager_attached_size(FLOATING_KEY);
        self.raise_floating_workspace_window(FLOATING_KEY, mount_identity(&mount), window, cx);
        window.defer(cx, move |window, cx| {
            view.update(cx, |view, cx| {
                if view.open && mount.is_current() && mount.matches(&view.mount) {
                    view.load(window, cx);
                }
            });
        });
        cx.notify();
    }
}

fn mount_identity(mount: &utility_mount::MountReceipt) -> floating_workspace::MountIdentity {
    floating_workspace::MountIdentity {
        generation: mount.generation(),
        session_epoch: mount.owner_identity(),
    }
}

pub(super) fn attached_frame(
    root: WeakEntity<RootWindow>,
    view: Entity<PathsView>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
) -> AnyElement {
    AttachedFrame { root, view, key, mount, palette, metrics }.into_any_element()
}

#[derive(IntoElement)]
struct AttachedFrame {
    root: WeakEntity<RootWindow>,
    view: Entity<PathsView>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
}

impl RenderOnce for AttachedFrame {
    fn render(self, window: &mut Window, app: &mut App) -> impl IntoElement {
        self.root.clone()
            .update(app, |root, cx| self.frame(root, window, cx))
            .ok().flatten().unwrap_or_else(|| Empty.into_any_element())
    }
}

impl AttachedFrame {
    #[inline(never)]
    fn frame(
        self,
        root: &mut RootWindow,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) -> Option<AnyElement> {
        let Self { ref view, ref key, ref mount, palette, metrics, .. } = self;
        if !root.floating_workspace_mount_is_current(*key, *mount, cx) {
            return None;
        }
        let fitted = root.floating_workspace.fit_client_window(
            *key,
            FLOATING_DEFAULT_SIZE,
            view.read(cx).collapsed.then_some(TITLE_HEIGHT),
        )?;
        let title_capture = root.floating_workspace.reserve_capture(
            *key,
            *mount,
            floating_workspace::PointerKind::Move,
        )?;
        let resize_capture = root.floating_workspace.reserve_capture(
            *key,
            *mount,
            floating_workspace::PointerKind::Resize,
        )?;
        Some(floating_frame(
            view.clone(),
            *key,
            *mount,
            fitted,
            root.root_scroll.bounds().origin,
            title_capture,
            resize_capture,
            palette,
            metrics,
            window,
            cx,
        ))
    }
}

fn floating_frame(
    view: Entity<PathsView>,
    key: floating_workspace::FloatingWindowKey,
    mount: floating_workspace::MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    workspace_origin: gpui::Point<gpui::Pixels>,
    title_capture: floating_workspace::PointerCapturePayload,
    resize_capture: floating_workspace::PointerCapturePayload,
    palette: multi_launcher::gui::theme::SemanticPalette,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    window: &Window,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let collapsed = view.read(cx).collapsed;
    let resize_focus = view.read(cx).resize_focus_handle();
    let pane_focus = view.read(cx).pane_focus_handle();
    let title_payload = super::FloatingWorkspacePointerPayload {
        capture: title_capture,
        resize: None,
        geometry: if collapsed {
            fitted.drag_visible_size()
        } else {
            fitted
        },
    };
    let title_mouse_down = title_payload.clone();
    let title_drag = title_payload;
    let resize_payload = super::FloatingWorkspacePointerPayload {
        capture: resize_capture,
        resize: None,
        geometry: fitted,
    };
    let resize_mouse_down = resize_payload.clone();
    let resize_drag = resize_payload;
    let (collapse_button, close_button) = view.update(cx, |view, cx| {
        (
            view.collapse_button(mount, cx),
            view.floating_close_button(key, mount, cx),
        )
    });
    let escape_owner = view.downgrade();
    let escape_action = move |_: &gpui_kit::base::input::Escape, window: &mut Window, app: &mut App| {
        let _ = escape_owner.update(app, |view, cx| {
            if view.floating_mount_is_current(mount) && view.current(window, cx) {
                view.cancel(window, cx);
                cx.stop_propagation();
            }
        });
    };
    let focused = view.read(cx).owns_floating_focus(window, cx);
    let title_bar = div()
        .id("multi-manager-paths-floating-titlebar")
        .role(Role::Group)
        .aria_label("MultiManager Settings title bar")
        .flex()
        .flex_shrink_0()
        .items_center()
        .w_full()
        .h(px(TITLE_HEIGHT))
        .px(px(metrics.panel_padding))
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(collapse_button)
        .child(
            div()
                .id("multi-manager-paths-floating-drag-region")
                .role(Role::Group)
                .aria_label("MultiManager Settings title bar drag region")
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                        root.begin_floating_workspace_pointer_capture(
                            &title_mouse_down,
                            event.position,
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .on_drag(title_drag, |_, _, _, cx| cx.new(|_| Empty))
                .child(Label::new("MultiManager Settings").text_size(px(metrics.heading_text_size))),
        )
        .child(close_button);
    let resize_handle = div()
        .id("multi-manager-paths-floating-resize-handle")
        .absolute()
        .right_0()
        .bottom_0()
        .size(px(26.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label("Resize MultiManager Settings window")
        .key_context("MultiManagerPathsPane")
        .track_focus(&resize_focus)
        .tab_index(0)
        .bg(appearance::to_hsla(palette.panel_surface))
        .text_color(appearance::to_hsla(palette.accent))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                root.begin_floating_workspace_pointer_capture(
                    &resize_mouse_down,
                    event.position,
                    window,
                    cx,
                );
                cx.stop_propagation();
            }),
        )
        .on_drag(resize_drag, |_, _, _, cx| cx.new(|_| Empty))
        .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers == Modifiers::default()
                && root.resize_floating_workspace_by_key(
                    key,
                    mount,
                    event.keystroke.key.as_str(),
                    window,
                    cx,
                )
            {
                cx.stop_propagation();
            }
        }))
        .child(Label::new("↘").text_size(px(metrics.heading_text_size)));
    floating_workspace::floating_frame(
        SharedString::from("multi-manager-paths-floating-frame"),
        "MultiManager Settings floating window",
        fitted.relative_to(workspace_origin),
        appearance::to_hsla(palette.window_surface),
        appearance::to_hsla(if focused {
            palette.focus
        } else {
            palette.control_border
        }),
        metrics.corner_radius,
        title_bar,
        div()
            .id("multi-manager-paths-floating-content")
            .relative()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .overflow_hidden()
            .children((!collapsed).then_some(view.clone()))
            .children((!collapsed).then_some(resize_handle)),
    )
    .capture_action(escape_action)
    .track_focus(&pane_focus)
    .key_context("MultiManagerPathsPane")
    .on_drop(cx.listener(|root, paths: &ExternalPaths, window, cx| {
        root.receive_external_drop(paths.0.iter().cloned().collect(), window, cx)
    }))
    .capture_any_mouse_down(cx.listener(|root, _, _, cx| {
        root.capture_root_pointer_down(cx);
    }))
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(move |root, _, window, cx| {
            root.raise_floating_utility_preserving_child_focus(key, mount, window, cx);
        }),
    )
    .on_drag_move(cx.listener(
        move |root, event: &DragMoveEvent<super::FloatingWorkspacePointerPayload>, _, cx| {
            let payload = event.drag(cx).clone();
            root.update_floating_workspace_pointer_drag(key, &payload, event.event.position, cx);
        },
    ))
    .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        can_retire_for_workspace, hotkey_poll_is_dirty, hotkey_poll_readout,
        hotkey_poll_value_for_save,
    };

    #[test]
    fn workspace_admission_rejects_scheduled_load_pending_dirty_or_uncertain_paths() {
        assert!(can_retire_for_workspace(false, false, false, false, false));
        assert!(can_retire_for_workspace(true, false, false, false, false));
        assert!(!can_retire_for_workspace(true, true, false, false, false));
        assert!(!can_retire_for_workspace(true, false, false, false, true));
        assert!(!can_retire_for_workspace(true, false, true, false, false));
        assert!(!can_retire_for_workspace(true, false, false, true, false));
    }

    #[test]
    fn explicit_save_clamps_an_untouched_legacy_interval_without_marking_it_dirty() {
        assert_eq!(hotkey_poll_readout(1), 10);
        assert_eq!(hotkey_poll_readout(250), 250);
        assert_eq!(hotkey_poll_readout(6000), 5000);
        assert_eq!(hotkey_poll_value_for_save("10", 1, false), Some(10));
        assert!(!hotkey_poll_is_dirty("10", 1, false));
    }

    #[test]
    fn intentional_poll_interval_edits_clamp_and_validate() {
        assert_eq!(hotkey_poll_value_for_save("-1", 250, true), Some(10));
        assert_eq!(hotkey_poll_value_for_save("+250", 250, true), Some(250));
        assert_eq!(hotkey_poll_value_for_save("1", 250, true), Some(10));
        assert_eq!(hotkey_poll_value_for_save("250", 250, true), Some(250));
        assert_eq!(hotkey_poll_value_for_save("6000", 250, true), Some(5000));
        assert_eq!(hotkey_poll_value_for_save("pending", 250, true), None);
        assert!(hotkey_poll_is_dirty("pending", 250, true));
    }
}
