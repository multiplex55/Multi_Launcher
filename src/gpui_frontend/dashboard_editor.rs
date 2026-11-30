//! Attached editor for the canonical checked Dashboard draft.
use super::*;
use gpui_kit::base::Selectable;
use multi_launcher::dashboard::checked_editor::{DashboardDraft, SaveError, SlotToken};
use multi_launcher::dashboard::widgets::WidgetRegistry;
use multi_launcher::plugin::Plugin;

pub(super) const FLOATING_KEY: floating_workspace::FloatingWindowKey =
    floating_workspace::FloatingWindowKey::DashboardEditor;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 510.0,
    height: 420.0,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 360.0,
    height: 260.0,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 1200.0,
    height: 1000.0,
};

pub(super) const HOST_KEY: &str = "dashboard-editor";

pub(super) const WAIT: &str = "Save or discard the Dashboard draft before closing.";

#[derive(Clone)]
struct PaintedSlot {
    token: SlotToken,
    widget: String,
    row: i32,
    col: i32,
    row_span: u8,
    col_span: u8,
}

#[derive(Clone)]
struct PaintedDraft {
    grid: multi_launcher::dashboard::config::GridConfig,
    slots: Vec<PaintedSlot>,
    preview_issue: Option<String>,
}

fn adjusted_coordinate(value: i32, delta: i32, minimum: i32) -> i32 {
    value.saturating_add(delta).max(minimum)
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    action.action == "dashboard:settings"
        && action.args.is_none()
        && search_providers::search_routed(
            [&multi_launcher::plugins::settings::SettingsPlugin as &dyn Plugin],
            query,
            enabled,
            caps,
        )
        .iter()
        .any(|(name, candidate)| name == "settings" && candidate == action)
}

#[derive(Clone)]
pub(super) struct HostAuthority {
    window: WindowId,
    native: NativeWindow,
    popout: bool,
    visibility: RootVisibility,
    visibility_revision: u64,
    mount: utility_mount::MountReceipt,
}

impl HostAuthority {
    pub(super) fn is_foreground(&self) -> bool {
        self.mount.is_current()
            && current_foreground_identity() == Some(self.native.identity)
            && json_utility::native_host_current(
                &self.visibility,
                self.visibility_revision,
                Some(self.native),
                self.popout,
            )
    }

    pub(super) fn authorizes_popout(&self, root: &RootWindow, window: &Window) -> bool {
        !self.popout
            && self.window == window.window_handle().window_id()
            && root.native_window == Some(self.native)
            && current_foreground_identity() == Some(self.native.identity)
            && json_utility::native_host_current(
                &self.visibility,
                self.visibility_revision,
                Some(self.native),
                false,
            )
    }

    fn owns(&self, editor: &Editor, window: &Window) -> bool {
        editor.open
            && self.window == window.window_handle().window_id()
            && self.window == editor.host.window_id()
            && self.mount.matches(&editor.mount)
            && self.is_foreground()
    }
}

pub(super) struct Editor {
    pub open: bool,
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) owner: utility_mount::MountOwner,
    pub(super) mount: utility_mount::MountReceipt,
    pub(super) host: AnyWindowHandle,
    pub(super) host_native: Option<NativeWindow>,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    load_after_rehost: bool,
    pub(super) settings_origin: Option<settings_editor::SettingsShellReceipt>,
    pub(super) transfer_source: Option<HostAuthority>,
    focus: FocusHandle,
    resize_focus: FocusHandle,
    body_scroll: ScrollHandle,
    slots_scroll: ScrollHandle,
    catalog_scroll: ScrollHandle,
    draft: Option<Arc<Mutex<DashboardDraft>>>,
    painted: Option<PaintedDraft>,
    selected: Option<SlotToken>,
    add_expanded: bool,
    show_preview: bool,
    swap: Option<SlotToken>,
    dirty: bool,
    pub(super) busy: bool,
    unverified: bool,
    revision: u64,
    pub(super) status: Option<String>,
    lease: Option<Arc<AtomicBool>>,
    blur: Option<Subscription>,
    activation: Option<Subscription>,
    last_closed_mount: Option<utility_mount::MountReceipt>,
    last_close_owned_focus: bool,
}

impl Editor {
    fn new(
        root: WeakEntity<RootWindow>,
        host: AnyWindowHandle,
        host_native: Option<NativeWindow>,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        Self {
            open: true,
            root,
            owner,
            mount,
            host,
            host_native,
            popout: false,
            rehosting: false,
            load_after_rehost: false,
            settings_origin: None,
            transfer_source: None,
            focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            body_scroll: ScrollHandle::new(),
            slots_scroll: ScrollHandle::new(),
            catalog_scroll: ScrollHandle::new(),
            draft: None,
            painted: None,
            selected: None,
            add_expanded: false,
            show_preview: false,
            swap: None,
            dirty: false,
            busy: false,
            unverified: false,
            revision: 0,
            status: None,
            lease: None,
            blur: None,
            activation: None,
            last_closed_mount: None,
            last_close_owned_focus: false,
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
        self.open
            && !self.popout
            && self.mount.is_current()
            && self.floating_mount_identity() == mount
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx) || self.resize_focus.is_focused(window)
    }
    pub(super) fn resize_focused(&self, window: &Window) -> bool {
        self.resize_focus.is_focused(window)
    }
    pub(super) fn focus_host(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.owns_focus(window, cx) {
            self.focus.focus(window, cx);
        }
    }
    pub(super) fn focus_pointer(
        &self,
        kind: floating_workspace::PointerKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            floating_workspace::PointerKind::Move => self.focus_host(window, cx),
            floating_workspace::PointerKind::Resize => self.resize_focus.focus(window, cx),
        }
    }
    pub(super) fn blocks_close(&self) -> bool {
        self.rehosting || self.busy || (self.open && (self.dirty || self.unverified))
    }
    pub(super) fn revoke(&mut self) {
        if let Some(lease) = &self.lease {
            lease.store(false, Ordering::Release);
        }
    }
    pub(super) fn mount_receipt(&self) -> utility_mount::MountReceipt {
        self.mount.clone()
    }
    pub(super) fn mount_is_current(&self, receipt: &utility_mount::MountReceipt) -> bool {
        self.open && self.mount.is_current() && self.mount.matches(receipt)
    }
    pub(super) fn closed_mount_owned_focus(&self, receipt: &utility_mount::MountReceipt) -> bool {
        !self.open
            && self.last_close_owned_focus
            && self
                .last_closed_mount
                .as_ref()
                .is_some_and(|closed| closed.matches(receipt))
    }
    fn current(&self, window: &Window, cx: &App) -> bool {
        !self.rehosting
            && window.is_window_active()
            && self
                .host_authority(cx)
                .is_some_and(|host| host.owns(self, window))
            && (self.popout
                || self.root.upgrade().is_some_and(|root| {
                    root.read(cx)
                        .external_owner_is_current(window.focused(cx).as_ref(), window, cx)
                }))
    }

    fn host_authority(&self, cx: &App) -> Option<HostAuthority> {
        let root = self.root.upgrade()?;
        let root = root.read(cx);
        let native = self.host_native?;
        if root.restart_admission.is_fenced() || !self.tracked_host(root, native) {
            return None;
        }
        Some(HostAuthority {
            window: self.host.window_id(),
            native,
            popout: self.popout,
            visibility: root.root_visibility.clone(),
            visibility_revision: root
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
            mount: self.mount.clone(),
        })
    }

    fn tracked_host(&self, root: &RootWindow, native: NativeWindow) -> bool {
        if self.popout {
            root.dashboard_editor_popup.as_ref().is_some_and(|popup| {
                popup.window.window_id() == self.host.window_id() && popup.native == Some(native)
            })
        } else {
            root.root_window
                .is_some_and(|window| window.window_id() == self.host.window_id())
                && root.native_window == Some(native)
        }
    }

    pub(super) fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.mount.is_current() && self.host.window_id() == id && self.popout == popout
    }

    fn request_rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.busy || !self.current(window, cx) || window.has_active_dialog(cx) {
            return false;
        }
        let Some(authority) = self.host_authority(cx) else {
            return false;
        };
        let gesture = hash_dock::Gesture {
            source: authority.native,
            foreground_authorized: true,
            visibility_revision: authority.visibility_revision,
        };
        let source = self.mount.clone();
        let target = !self.popout;
        self.transfer_source = Some(authority);
        self.rehosting = true;
        let root = self.root.clone();
        window.defer(cx, move |_, app| {
            let _ = root.update(app, |root, cx| {
                root.start_dashboard_editor_rehost(target, gesture, source, cx)
            });
        });
        cx.notify();
        true
    }

    pub(super) fn set_host_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value {
            self.transfer_source = None;
            self.settings_origin = None;
            if std::mem::take(&mut self.load_after_rehost) {
                let mount = self.mount.clone();
                cx.spawn(async move |weak, cx| {
                    let _ = weak.update(cx, |view, cx| {
                        if view.mount_is_current(&mount) && !view.rehosting && view.draft.is_none()
                        {
                            view.begin_load(cx);
                        }
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    pub(super) fn retire_host(&mut self) {
        self.revoke();
        self.open = false;
        self.owner.retire();
        self.draft = None;
    }

    fn review_is_current(
        &self,
        authority: &HostAuthority,
        revision: u64,
        window: &Window,
        cx: &App,
    ) -> bool {
        !self.busy
            && self.revision == revision
            && authority.owns(self, window)
            && self
                .root
                .upgrade()
                .is_some_and(|root| !root.read(cx).restart_admission.is_fenced())
    }

    fn recover_after_settlement(&self, cx: &mut Context<Self>) {
        if self.popout {
            let root = self.root.clone();
            cx.spawn(async move |_, cx| {
                let _ = root.update(cx, |root, cx| root.recover_dashboard_editor(cx));
            })
            .detach();
        }
    }

    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.current(window, cx) || window.has_active_dialog(cx) {
            return;
        }
        self.begin_load(cx);
    }

    fn begin_load(&mut self, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let receiver = match root
            .settings_save_workers
            .begin_dashboard_editor_read(root.dashboard_source.path().to_owned())
        {
            Ok(receiver) => receiver,
            Err(error) => {
                self.status = Some(error);
                cx.notify();
                return;
            }
        };
        self.busy = true;
        let receipt = self.mount.clone();
        let task = cx.background_executor().spawn(async move {
            receiver
                .recv()
                .map_err(|error| error.to_string())
                .and_then(|result| result.map_err(|error| error.to_string()))
        });
        cx.spawn(async move |weak, cx| {
            let _permit = permit;
            let result = task.await;
            let _ = weak.update(cx, |view, cx| {
                if !receipt.is_current() || !receipt.matches(&view.mount) {
                    return;
                }
                view.busy = false;
                match result {
                    Ok(draft) => {
                        view.revision = view.revision.wrapping_add(1);
                        view.painted = None;
                        view.draft = Some(Arc::new(Mutex::new(draft)));
                        view.selected = None;
                        view.swap = None;
                        view.dirty = false;
                        view.unverified = false;
                        view.status = None;
                        let _ = view.root.update(cx, |root, _| {
                            root.dashboard_source.request_reload();
                            if root.restart_status.as_deref() == Some(WAIT) {
                                root.restart_status = None;
                            }
                        });
                    }
                    Err(error) => view.status = Some(format!("Could not load Dashboard: {error}")),
                }
                view.recover_after_settlement(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn request_reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.current(window, cx) || window.has_active_dialog(cx) {
            return;
        }
        if !self.dirty || self.unverified {
            self.load(window, cx);
            return;
        }
        let weak = cx.entity().downgrade();
        let revision = self.revision;
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        window.open_alert_dialog(cx, move |alert, _, _| {
            let weak = weak.clone();
            let authority = authority.clone();
            alert
                .title(Label::new("Discard Dashboard draft and reload?"))
                .description(Label::new(
                    "The current draft will be replaced only if loading succeeds.",
                ))
                .confirm()
                .close_button(true)
                .keyboard(true)
                .on_ok(move |_, window, app| {
                    weak.update(app, |view, cx| {
                        if !view.review_is_current(&authority, revision, window, cx) {
                            return false;
                        }
                        view.begin_load(cx);
                        true
                    })
                    .unwrap_or(false)
                })
        });
    }
    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy
            || self.unverified
            || !self.dirty
            || !self.current(window, cx)
            || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(draft) = self.draft.clone() else {
            return;
        };
        let Some(focus) = window.focused(cx) else {
            return;
        };
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let root = root.read(cx);
        let Some(permit) = root.restart_admission.admit() else {
            return;
        };
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        let admission = root.restart_admission.clone();
        let mount = self.mount.clone();
        let lease = Arc::new(AtomicBool::new(true));
        let worker_lease = lease.clone();
        let current = Arc::new(move || {
            worker_lease.load(Ordering::Acquire)
                && !admission.is_fenced()
                && authority.is_foreground()
        });
        let workers = root.settings_save_workers.clone();
        let blur = lease.clone();
        self.blur = Some(cx.on_blur(&focus, window, move |_, _, _| {
            blur.store(false, Ordering::Release)
        }));
        let inactive = lease.clone();
        self.activation = Some(cx.observe_window_activation(window, move |_, window, _| {
            if !window.is_window_active() {
                inactive.store(false, Ordering::Release);
            }
        }));
        self.lease = Some(lease.clone());
        self.busy = true;
        self.status = None;
        let weak = cx.entity().downgrade();
        let draft_revision = self.revision;
        window.defer(cx, move |window, app| {
            let _ = weak.update(app, |view, cx| {
                if !view.busy
                    || !mount.is_current()
                    || !mount.matches(&view.mount)
                    || view.revision != draft_revision
                    || !view
                        .draft
                        .as_ref()
                        .is_some_and(|live| Arc::ptr_eq(live, &draft))
                    || !lease.load(Ordering::Acquire)
                    || !focus.is_focused(window)
                    || !view.current(window, cx)
                    || window.has_active_dialog(cx)
                    || !current()
                {
                    view.busy = false;
                    view.lease = None;
                    view.blur = None;
                    view.activation = None;
                    view.status = Some("Dashboard save was superseded; try again.".into());
                    cx.notify();
                    return;
                }
                let (receiver, token) = match workers.begin_dashboard_editor_save(draft, current) {
                    Ok(value) => value,
                    Err(error) => {
                        view.busy = false;
                        view.lease = None;
                        view.blur = None;
                        view.activation = None;
                        view.status = Some(error);
                        cx.notify();
                        return;
                    }
                };
                let task = cx
                    .background_executor()
                    .spawn(async move { receiver.recv() });
                cx.spawn(async move |weak, cx| {
                    let _permit = permit;
                    let result = task.await;
                    workers.acknowledge_boolean_preference_save(token.id());
                    // Settle the issued write against the retained draft even if the host is gone.
                    let _ = weak.update(cx, |view, cx| {
                        if !mount.is_current() || !mount.matches(&view.mount) {
                            return;
                        }
                        view.busy = false;
                        view.lease = None;
                        view.blur = None;
                        view.activation = None;
                        match result {
                            Ok(Ok(())) => {
                                view.dirty = false;
                                view.status = Some("Dashboard saved.".into());
                                let _ = view.root.update(cx, |root, _| {
                                    root.dashboard_source.request_reload();
                                    if root.restart_status.as_deref() == Some(WAIT) {
                                        root.restart_status = None;
                                    }
                                });
                            }
                            Ok(Err(SaveError::CommittedUnverified)) => {
                                view.unverified = true;
                                view.status = Some(
                                    "Dashboard may have been saved; reload before editing.".into(),
                                );
                            }
                            Ok(Err(error)) => view.status = Some(error.to_string()),
                            Err(error) => {
                                view.unverified = true;
                                view.status = Some(format!(
                                    "Dashboard save ended without confirmation: {error}"
                                ));
                            }
                        }
                        view.recover_after_settlement(cx);
                        cx.notify();
                    });
                })
                .detach();
            });
        });
        cx.notify();
    }
    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || !self.current(window, cx) || window.has_active_dialog(cx) {
            return;
        }
        if !self.dirty && !self.unverified {
            self.finish_close(window, cx);
            return;
        }
        let weak = cx.entity().downgrade();
        let revision = self.revision;
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        window.open_alert_dialog(cx, move |alert, _, _| {
            let weak = weak.clone();
            let authority = authority.clone();
            alert
                .title(Label::new("Discard Dashboard draft?"))
                .description(Label::new("Unsaved Dashboard changes will be discarded."))
                .confirm()
                .close_button(true)
                .keyboard(true)
                .on_ok(move |_, window, app| {
                    weak.update(app, |view, cx| {
                        if !view.review_is_current(&authority, revision, window, cx) {
                            return false;
                        }
                        window.close_dialog(cx);
                        view.finish_close(window, cx);
                        false
                    })
                    .unwrap_or(false)
                })
        });
    }
    fn finish_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let focused = self.owns_focus(window, cx);
        self.last_closed_mount = Some(self.mount.clone());
        self.last_close_owned_focus = focused;
        self.open = false;
        self.owner.retire();
        self.draft = None;
        self.dirty = false;
        self.unverified = false;
        let _ = self.root.update(cx, |root, _| {
            root.floating_workspace.unmount(FLOATING_KEY);
            if root.restart_status.as_deref() == Some(WAIT) {
                root.restart_status = None;
            }
        });
        if self.popout {
            window.defer(cx, |window, _| window.remove_window());
        } else if focused {
            let _ = self
                .root
                .update(cx, |root, cx| root.query.focus_handle(cx).focus(window, cx));
        }
        cx.notify();
    }

    fn edit(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        update: impl FnOnce(&mut DashboardDraft) -> anyhow::Result<()>,
    ) {
        if self.busy || self.unverified || !self.current(window, cx) || window.has_active_dialog(cx)
        {
            return;
        }
        let Some(draft) = self.draft.clone() else {
            return;
        };
        let result = draft
            .lock()
            .map_err(|_| "Dashboard draft unavailable".to_owned())
            .and_then(|mut draft| update(&mut draft).map_err(|error| error.to_string()));
        match result {
            Ok(()) => {
                self.dirty = true;
                self.revision = self.revision.wrapping_add(1);
                self.status = None;
            }
            Err(error) => self.status = Some(error),
        }
        cx.notify();
    }

    fn remove_review(&mut self, token: SlotToken, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy || self.unverified || !self.current(window, cx) || window.has_active_dialog(cx)
        {
            return;
        }
        let weak = cx.entity().downgrade();
        let revision = self.revision;
        let description = self
            .painted
            .as_ref()
            .and_then(|draft| draft.slots.iter().find(|row| row.token == token))
            .map(|row| {
                format!(
                    "Remove {} at row {}, column {}?",
                    row.widget, row.row, row.col
                )
            })
            .unwrap_or_else(|| "Remove the selected widget?".into());
        let Some(authority) = self.host_authority(cx) else {
            return;
        };
        window.open_alert_dialog(cx, move |alert, _, _| {
            let weak = weak.clone();
            let authority = authority.clone();
            let description = description.clone();
            alert
                .title(Label::new("Remove Dashboard widget?"))
                .description(Label::new(description))
                .confirm()
                .close_button(true)
                .keyboard(true)
                .on_ok(move |_, window, app| {
                    weak.update(app, |view, cx| {
                        if !view.review_is_current(&authority, revision, window, cx)
                            || view.unverified
                            || view.selected != Some(token)
                        {
                            return false;
                        }
                        let Some(draft) = view.draft.clone() else {
                            return false;
                        };
                        let outcome = draft
                            .lock()
                            .map_err(|_| "Dashboard draft unavailable".to_owned())
                            .and_then(|mut draft| {
                                draft.remove(token).map_err(|error| error.to_string())
                            });
                        match outcome {
                            Ok(()) => {
                                view.selected = None;
                                view.swap = None;
                                view.dirty = true;
                                view.revision = view.revision.wrapping_add(1);
                                view.status = None;
                                cx.notify();
                                true
                            }
                            Err(error) => {
                                view.status = Some(error);
                                cx.notify();
                                false
                            }
                        }
                    })
                    .unwrap_or(false)
                })
        });
    }
}

impl Editor {
    #[inline(never)]
    fn grid_controls(&self, disabled: bool, cx: &mut Context<Self>) -> Div {
        let mut controls = div().flex().flex_wrap().gap_2();
        for (id, label, rows, delta) in [
            ("rows-less", "Rows −", true, -1i16),
            ("rows-more", "Rows +", true, 1),
            ("cols-less", "Columns −", false, -1),
            ("cols-more", "Columns +", false, 1),
        ] {
            let receipt = self.mount.clone();
            let epoch = self.revision;
            controls = controls.child(
                Button::new(id)
                    .label(label)
                    .small()
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !receipt.is_current()
                            || !receipt.matches(&view.mount)
                            || view.revision != epoch
                        {
                            return;
                        }
                        view.edit(window, cx, |draft| {
                            let mut grid = draft.grid().clone();
                            let old = if rows { grid.rows } else { grid.cols };
                            let value = (i16::from(old) + delta).clamp(1, 255) as u8;
                            if rows {
                                grid.rows = value;
                            } else {
                                grid.cols = value;
                            }
                            draft.set_grid(grid);
                            Ok(())
                        });
                    })),
            );
        }
        controls
    }

    fn drop_preview_slot(
        &mut self,
        bounds: Bounds<Pixels>,
        drag: &PreviewDrag,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.show_preview
            || !self.mount_is_current(&drag.receipt)
            || self.revision != drag.revision
            || bounds.size.width <= px(0.0)
            || bounds.size.height <= px(0.0)
        {
            return;
        }
        let Some(origin) = drag.origin.get() else {
            return;
        };
        let delta = window.mouse_position() - origin;
        let Some(draft) = self.painted.as_ref() else {
            return;
        };
        let Some(slot) = draft.slots.iter().find(|slot| slot.token == drag.token) else {
            return;
        };
        let row_span = slot.row_span.max(1);
        let col_span = slot.col_span.max(1);
        let row = slot
            .row
            .saturating_add(
                (delta.y / bounds.size.height * f32::from(draft.grid.rows)).round() as i32,
            )
            .clamp(0, i32::from(draft.grid.rows.saturating_sub(row_span)));
        let col = slot
            .col
            .saturating_add(
                (delta.x / bounds.size.width * f32::from(draft.grid.cols)).round() as i32,
            )
            .clamp(0, i32::from(draft.grid.cols.saturating_sub(col_span)));
        if (row, col) == (slot.row, slot.col) {
            return;
        }
        self.select_slot(drag.token, &drag.receipt, drag.revision, window, cx);
        self.edit(window, cx, |draft| {
            draft.set_placement(drag.token, row, col, row_span, col_span)
        });
    }

    fn select_slot(
        &mut self,
        token: SlotToken,
        receipt: &utility_mount::MountReceipt,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mount_is_current(receipt)
            && self.revision == revision
            && !self.busy
            && !self.unverified
            && self.current(window, cx)
            && !window.has_active_dialog(cx)
        {
            self.selected = Some(token);
            cx.notify();
        }
    }

    #[inline(never)]
    fn slot_list(
        &self,
        slots: &[PaintedSlot],
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mut list = div()
            .id("dashboard-editor-slots")
            .flex()
            .flex_col()
            .gap_2()
            .max_h(px(220.0))
            .overflow_y_scroll()
            .track_scroll(&self.slots_scroll);
        for slot in slots {
            let token = slot.token;
            let receipt = self.mount.clone();
            let epoch = self.revision;
            list = list.child(
                Button::new(SharedString::from(format!(
                    "dashboard-editor-slot-{token:?}"
                )))
                .label(format!(
                    "{} · ({}, {}) · {}×{}",
                    slot.widget, slot.row, slot.col, slot.row_span, slot.col_span
                ))
                .small()
                .disabled(disabled)
                .selected(self.selected == Some(token))
                .on_click(cx.listener(move |view, _, window, cx| {
                    view.select_slot(token, &receipt, epoch, window, cx);
                })),
            );
        }
        list
    }

    #[inline(never)]
    fn slot_controls(&self, item: &PaintedSlot, disabled: bool, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_1();
        let token = item.token;
        let mut placement = div().flex().flex_wrap().gap_2();
        for (id, label, field, delta) in [
            ("up", "Up", 0, -1i32),
            ("down", "Down", 0, 1),
            ("left", "Left", 1, -1),
            ("right", "Right", 1, 1),
            ("shorter", "Height −", 2, -1),
            ("taller", "Height +", 2, 1),
            ("narrower", "Width −", 3, -1),
            ("wider", "Width +", 3, 1),
        ] {
            let receipt = self.mount.clone();
            let epoch = self.revision;
            placement = placement.child(
                Button::new(id)
                    .label(label)
                    .small()
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !receipt.is_current()
                            || !receipt.matches(&view.mount)
                            || view.revision != epoch
                            || view.selected != Some(token)
                        {
                            return;
                        }
                        view.edit(window, cx, |draft| {
                            let slot = draft
                                .slots()
                                .iter()
                                .find(|row| row.token == token)
                                .ok_or_else(|| anyhow::anyhow!("Dashboard slot changed"))?
                                .slot
                                .clone();
                            let mut values = [
                                slot.row,
                                slot.col,
                                i32::from(slot.row_span.max(1)),
                                i32::from(slot.col_span.max(1)),
                            ];
                            values[field] = adjusted_coordinate(
                                values[field],
                                delta,
                                if field < 2 { 0 } else { 1 },
                            );
                            draft.set_placement(
                                token,
                                values[0],
                                values[1],
                                values[2].min(255) as u8,
                                values[3].min(255) as u8,
                            )
                        });
                    })),
            );
        }
        panel = panel.child(placement);
        let receipt = self.mount.clone();
        let epoch = self.revision;
        panel = panel.child(
            Button::new("dashboard-editor-remove")
                .label("Remove…")
                .disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if receipt.is_current()
                        && receipt.matches(&view.mount)
                        && view.revision == epoch
                        && view.selected == Some(token)
                    {
                        view.remove_review(token, window, cx);
                    }
                })),
        );
        let receipt = self.mount.clone();
        let epoch = self.revision;
        panel = panel.child(
            Button::new("dashboard-editor-swap")
                .label(if self.swap.is_some() {
                    "Swap with selected"
                } else {
                    "Choose for swap"
                })
                .disabled(disabled)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if !receipt.is_current()
                        || !receipt.matches(&view.mount)
                        || view.revision != epoch
                        || view.selected != Some(token)
                        || !view.current(window, cx)
                    {
                        return;
                    }
                    if let Some(first) = view.swap.take() {
                        if first != token {
                            view.edit(window, cx, |draft| draft.swap(first, token));
                        }
                    } else {
                        view.swap = Some(token);
                        cx.notify();
                    }
                })),
        );
        panel
    }

    #[inline(never)]
    fn preview(&self, draft: &PaintedDraft, cx: &mut Context<Self>) -> Stateful<Div> {
        let receipt = self.mount.clone();
        let toggle = Button::new("dashboard-editor-preview-toggle")
            .label(if self.show_preview {
                "Hide preview"
            } else {
                "Show preview"
            })
            .small()
            .selected(self.show_preview)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.mount_is_current(&receipt)
                    && !view.busy
                    && view.current(window, cx)
                    && !window.has_active_dialog(cx)
                {
                    view.show_preview = !view.show_preview;
                    cx.notify();
                }
            }));
        let mut preview = div()
            .id("dashboard-editor-preview")
            .role(Role::Group)
            .aria_label("Dashboard layout preview")
            .flex()
            .flex_col()
            .gap_1()
            .child(div().flex().child(toggle));
        if self.show_preview {
            if let Some(issue) = &draft.preview_issue {
                let color = appearance::to_hsla(appearance::current(cx).palette.error);
                preview = preview.child(
                    div()
                        .id("dashboard-editor-preview-issue")
                        .role(Role::Status)
                        .text_color(color)
                        .child(issue.clone()),
                );
            }
            preview = preview.child(PreviewGrid {
                rows: draft.grid.rows,
                cols: draft.grid.cols,
                slots: draft.slots.clone(),
                selected: self.selected,
                editor: cx.weak_entity(),
                receipt: self.mount.clone(),
                revision: self.revision,
                disabled: self.busy || self.unverified,
            });
        }
        preview
    }

    fn add_toggle(&self, disabled: bool, cx: &mut Context<Self>) -> Button {
        let receipt = self.mount.clone();
        Button::new("dashboard-editor-add-toggle")
            .label(if self.add_expanded {
                "Hide widgets"
            } else {
                "Add slot…"
            })
            .small()
            .selected(self.add_expanded)
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.mount_is_current(&receipt)
                    && !view.busy
                    && !view.unverified
                    && view.current(window, cx)
                    && !window.has_active_dialog(cx)
                {
                    view.add_expanded = !view.add_expanded;
                    cx.notify();
                }
            }))
    }

    #[inline(never)]
    fn add_list(&self, disabled: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut add = div()
            .id("dashboard-editor-add")
            .flex()
            .flex_col()
            .gap_2()
            .max_h(px(150.0))
            .overflow_y_scroll()
            .track_scroll(&self.catalog_scroll)
            .role(Role::Group)
            .aria_label("Available Dashboard widgets");
        for name in WidgetRegistry::with_defaults().names() {
            let label = name.clone();
            let receipt = self.mount.clone();
            let epoch = self.revision;
            add = add.child(
                Button::new(SharedString::from(format!("dashboard-add-{name}")))
                    .label(label)
                    .small()
                    .disabled(disabled)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !receipt.is_current()
                            || !receipt.matches(&view.mount)
                            || view.revision != epoch
                        {
                            return;
                        }
                        view.edit(window, cx, |draft| {
                            let grid = draft.grid();
                            let pos = (0..i32::from(grid.rows))
                                .flat_map(|row| {
                                    (0..i32::from(grid.cols)).map(move |col| (row, col))
                                })
                                .find(|(row, col)| {
                                    !draft.slots().iter().any(|item| {
                                        i64::from(*row) >= i64::from(item.slot.row)
                                            && i64::from(*col) >= i64::from(item.slot.col)
                                            && i64::from(*row)
                                                < i64::from(item.slot.row)
                                                    + i64::from(item.slot.row_span.max(1))
                                            && i64::from(*col)
                                                < i64::from(item.slot.col)
                                                    + i64::from(item.slot.col_span.max(1))
                                    })
                                })
                                .ok_or_else(|| anyhow::anyhow!("No free Dashboard cell"))?;
                            draft.add(&name, pos.0, pos.1, &WidgetRegistry::with_defaults())?;
                            Ok(())
                        });
                    })),
            );
        }
        add
    }
}

#[derive(IntoElement)]
struct PreviewGrid {
    rows: u8,
    cols: u8,
    slots: Vec<PaintedSlot>,
    selected: Option<SlotToken>,
    editor: WeakEntity<Editor>,
    receipt: utility_mount::MountReceipt,
    revision: u64,
    disabled: bool,
}

struct PreviewDrag {
    token: SlotToken,
    receipt: utility_mount::MountReceipt,
    revision: u64,
    origin: Rc<Cell<Option<Point<Pixels>>>>,
}

impl RenderOnce for PreviewGrid {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let rows = f32::from(self.rows.max(1));
        let cols = f32::from(self.cols.max(1));
        let palette = appearance::current(cx).palette;
        let border = appearance::to_hsla(palette.control_border);
        let bounds = Rc::new(RefCell::new(None));
        let measured = bounds.clone();
        let editor = self.editor.clone();
        let mut preview = div()
            .id("dashboard-preview-grid")
            .relative()
            .h(px(128.0))
            .flex_shrink_0()
            .border_1()
            .border_color(border)
            .overflow_hidden()
            .child(
                canvas(
                    move |bounds, _, _| *measured.borrow_mut() = Some(bounds),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .on_drop(move |drag: &PreviewDrag, window, app| {
                let Some(bounds) = bounds.borrow().clone() else {
                    return;
                };
                let _ = editor.update(app, |view, cx| {
                    view.drop_preview_slot(bounds, drag, window, cx)
                });
            });
        for row in 1..self.rows {
            preview = preview.child(
                div()
                    .absolute()
                    .top(gpui::relative(f32::from(row) / rows))
                    .w_full()
                    .h(px(1.0))
                    .bg(border),
            );
        }
        for col in 1..self.cols {
            preview = preview.child(
                div()
                    .absolute()
                    .left(gpui::relative(f32::from(col) / cols))
                    .h_full()
                    .w(px(1.0))
                    .bg(border),
            );
        }
        for slot in &self.slots {
            preview = preview.child(self.tile(slot, rows, cols, palette));
        }
        preview
    }
}

impl PreviewGrid {
    #[inline(never)]
    fn tile(
        &self,
        slot: &PaintedSlot,
        rows: f32,
        cols: f32,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Stateful<Div> {
        let editor = self.editor.clone();
        let receipt = self.receipt.clone();
        let revision = self.revision;
        let token = slot.token;
        let drag = PreviewDrag {
            token,
            receipt: receipt.clone(),
            revision,
            origin: Rc::new(Cell::new(None)),
        };
        let border = if self.selected == Some(token) {
            palette.focus
        } else {
            palette.control_border
        };
        let tile = div()
            .id(SharedString::from(format!(
                "dashboard-preview-tile-{token:?}"
            )))
            .absolute()
            .left(gpui::relative(slot.col as f32 / cols))
            .top(gpui::relative(slot.row as f32 / rows))
            .w(gpui::relative(f32::from(slot.col_span.max(1)) / cols))
            .h(gpui::relative(f32::from(slot.row_span.max(1)) / rows))
            .overflow_hidden()
            .border_1()
            .border_color(appearance::to_hsla(border))
            .bg(appearance::to_hsla(palette.panel_surface))
            .px_1()
            .child(
                Label::new(slot.widget.clone()).id(SharedString::from(format!(
                    "dashboard-preview-slot-{token:?}"
                ))),
            );
        if self.disabled {
            return tile;
        }
        let origin = drag.origin.clone();
        tile.role(Role::Button)
            .aria_label(format!(
                "Select {} at row {}, column {}",
                slot.widget, slot.row, slot.col
            ))
            .tab_index(0)
            .focus(|style| style.border_color(appearance::to_hsla(palette.focus)))
            .cursor(CursorStyle::PointingHand)
            .on_mouse_down(MouseButton::Left, move |event, _, _| {
                origin.set(Some(event.position));
            })
            .on_drag(drag, |_, _, _, app| app.new(|_| Empty))
            .on_click(move |_, window, app| {
                let _ = editor.update(app, |view, cx| {
                    view.select_slot(token, &receipt, revision, window, cx)
                });
            })
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut panel = div()
            .id("dashboard-editor-controls")
            .track_scroll(&self.body_scroll)
            .flex()
            .flex_1()
            .flex_col()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .gap_2()
            .p_2();
        if let Some(snapshot) = self.draft.as_ref().and_then(|draft| {
            draft.try_lock().ok().map(|draft| PaintedDraft {
                grid: draft.grid().clone(),
                slots: draft
                    .slots()
                    .iter()
                    .map(|item| PaintedSlot {
                        token: item.token,
                        widget: item.slot.widget.clone(),
                        row: item.slot.row,
                        col: item.slot.col,
                        row_span: item.slot.row_span,
                        col_span: item.slot.col_span,
                    })
                    .collect(),
                preview_issue: self
                    .show_preview
                    .then(|| draft.validate().err())
                    .flatten()
                    .map(|error| error.to_string()),
            })
        }) {
            self.painted = Some(snapshot);
        }
        let snapshot = self.painted.clone();
        let disabled = self.busy || self.unverified;
        if let Some(draft) = snapshot {
            let grid = &draft.grid;
            let slots = &draft.slots;
            panel = panel
                .child(Label::new(format!(
                    "Grid: {} rows × {} columns",
                    grid.rows, grid.cols
                )))
                .child(self.grid_controls(disabled, cx))
                .child(self.preview(&draft, cx))
                .child(div().flex().child(self.add_toggle(disabled, cx)));
            if self.add_expanded {
                panel = panel.child(self.add_list(disabled, cx));
            }
            panel = panel.child(self.slot_list(slots, disabled, cx));
            if let Some(item) = slots.iter().find(|slot| Some(slot.token) == self.selected) {
                panel = panel.child(self.slot_controls(item, disabled, cx));
            }
        }
        if let Some(status) = &self.status {
            panel = panel.child(Label::new(status.clone()).id("dashboard-editor-status"));
        }
        div()
            .id("dashboard-editor")
            .role(Role::Group)
            .aria_label("Dashboard Editor")
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.0))
            .child(panel)
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_shrink_0()
                    .p_2()
                    .pr_6()
                    .child(
                        Button::new("dashboard-editor-save")
                            .small()
                            .label("Save")
                            .disabled(disabled || !self.dirty)
                            .on_click(cx.listener(|view, _, window, cx| view.save(window, cx))),
                    )
                    .child(
                        Button::new("dashboard-editor-reload")
                            .small()
                            .label("Reload")
                            .disabled(self.busy)
                            .on_click(
                                cx.listener(|view, _, window, cx| view.request_reload(window, cx)),
                            ),
                    )
                    .child(
                        Button::new("dashboard-editor-host")
                            .small()
                            .label(if self.popout { "Dock" } else { "Pop Out" })
                            .disabled(self.busy || self.rehosting)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.request_rehost(window, cx);
                            })),
                    )
                    .child(
                        Button::new("dashboard-editor-close")
                            .small()
                            .label("Cancel / Close")
                            .disabled(self.busy)
                            .on_click(cx.listener(|view, _, window, cx| view.close(window, cx))),
                    ),
            )
    }
}

#[inline(never)]
pub(super) fn render_current_frame(
    root: &mut RootWindow,
    window: &Window,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.dashboard_editor.clone()?;
    let editor = view.read(cx);
    let mount = editor.floating_mount_identity();
    if editor.host.window_id() != window.window_handle().window_id()
        || !root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx)
    {
        return None;
    }
    let workspace = &mut root.floating_workspace;
    let available = root
        .root_body_viewport
        .unwrap_or_else(|| root_scroll_viewport_size(root.root_scroll.bounds()));
    let preferred = workspace.preferred_size(FLOATING_KEY, DEFAULT_SIZE);
    let fitted = workspace.fitted_rect(FLOATING_KEY, preferred, available)?;
    let movement =
        workspace.reserve_capture(FLOATING_KEY, mount, floating_workspace::PointerKind::Move)?;
    let resize =
        workspace.reserve_capture(FLOATING_KEY, mount, floating_workspace::PointerKind::Resize)?;
    Some(
        FloatingEditor {
            root: cx.weak_entity(),
            view,
            mount,
            fitted,
            movement,
            resize,
            metrics,
            palette,
        }
        .into_any_element(),
    )
}

#[derive(IntoElement)]
struct FloatingEditor {
    root: WeakEntity<RootWindow>,
    view: Entity<Editor>,
    mount: floating_workspace::MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    movement: floating_workspace::PointerCapturePayload,
    resize: floating_workspace::PointerCapturePayload,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
}

impl RenderOnce for FloatingEditor {
    fn render(self, _: &mut Window, app: &mut App) -> impl IntoElement {
        self.root
            .clone()
            .update(app, |root, cx| {
                root.floating_workspace_mount_is_current(FLOATING_KEY, self.mount, cx)
                    .then(|| self.frame(cx))
            })
            .ok()
            .flatten()
            .unwrap_or_else(|| Empty.into_any_element())
    }
}

impl FloatingEditor {
    #[inline(never)]
    fn frame(self, cx: &mut Context<RootWindow>) -> AnyElement {
        let Self {
            view,
            mount,
            fitted,
            movement,
            resize,
            metrics,
            palette,
            ..
        } = self;
        let title = div()
            .id("dashboard-editor-title")
            .role(Role::Group)
            .flex()
            .flex_shrink_0()
            .items_center()
            .h(px(34.0))
            .px(px(metrics.panel_padding))
            .child(Label::new("Dashboard Editor").text_size(px(metrics.heading_text_size)));
        let title = floating_workspace::pointer_region(title, movement, fitted, cx);
        let resize_focus = view.read(cx).resize_focus.clone();
        let grip = div()
            .id("dashboard-editor-resize")
            .absolute()
            .bottom_0()
            .right_0()
            .size(px(20.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button)
            .aria_label("Resize Dashboard Editor")
            .track_focus(&resize_focus)
            .tab_index(0)
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if event.keystroke.modifiers == Modifiers::default()
                    && root.resize_floating_workspace_by_key(
                        FLOATING_KEY,
                        mount,
                        event.keystroke.key.as_str(),
                        window,
                        cx,
                    )
                {
                    cx.stop_propagation();
                }
            }))
            .child(Label::new("↘"));
        let grip = floating_workspace::pointer_region(grip, resize, fitted, cx);
        let close_view = view.downgrade();
        floating_workspace::floating_frame(
            "dashboard-editor-frame".into(),
            "Dashboard Editor",
            fitted,
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            div()
                .relative()
                .flex()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .child(view)
                .child(grip),
        )
        .capture_any_mouse_down(cx.listener(|root, _, _, cx| root.capture_root_pointer_down(cx)))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(FLOATING_KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    FLOATING_KEY,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .capture_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.modifiers != Modifiers::default()
                || event.keystroke.key != "escape"
                || !root.floating_workspace_mount_is_current(FLOATING_KEY, mount, cx)
                || window.has_active_dialog(cx)
            {
                return;
            }
            window.prevent_default();
            cx.stop_propagation();
            if event.is_held || root.pane_escape_latched {
                return;
            }
            root.pane_escape_latched = true;
            let close_view = close_view.clone();
            window.defer(cx, move |window, app| {
                let _ = close_view.update(app, |view, cx| {
                    if view.floating_mount_is_current(mount) && view.owns_focus(window, cx) {
                        view.close(window, cx);
                    }
                });
            });
        }))
        .into_any_element()
    }
}

impl RootWindow {
    pub(super) fn recover_dashboard_editor(&mut self, cx: &mut Context<Self>) {
        if self.dashboard_editor_popup.is_some()
            || !self.dashboard_editor_retiring.is_empty()
            || self.restart_admission.is_fenced()
        {
            return;
        }
        let (Some(view), Some(host)) = (self.dashboard_editor.clone(), self.root_window) else {
            return;
        };
        let native = self.native_window;
        let mount = view.update(cx, |view, cx| {
            if !view.open || !view.popout || view.busy || view.rehosting {
                return None;
            }
            view.host = host;
            view.host_native = native;
            view.popout = false;
            view.mount = view.owner.attach();
            view.status = Some("Dashboard Editor returned to the launcher.".into());
            cx.notify();
            Some(view.floating_mount_identity())
        });
        if let Some(mount) = mount {
            self.floating_workspace
                .mount_preserving_focus(FLOATING_KEY, mount);
            cx.notify();
        }
    }

    pub(super) fn open_dashboard_editor_from_native_settings(
        &mut self,
        receipt: settings_editor::SettingsShellReceipt,
        cx: &mut Context<Self>,
    ) {
        let (Some(host), Some(native)) = (self.root_window, self.native_window) else {
            return;
        };
        if let Some(view) = &self.dashboard_editor
            && view.read(cx).open
            && view.read(cx).popout
        {
            if let Some(popup) = &self.dashboard_editor_popup
                && view.read(cx).mounted(popup.window.window_id(), true)
                && let Some(native) = popup.native
                && checked_hash_popup_visible(native)
            {
                let _ = activate_native_window(native);
            }
            return;
        }
        let view = if let Some(view) = self
            .dashboard_editor
            .clone()
            .filter(|view| view.read(cx).open)
        {
            view
        } else {
            let root = cx.weak_entity();
            let view = cx.new(|cx| Editor::new(root, host, Some(native), cx));
            self.floating_workspace
                .mount(FLOATING_KEY, view.read(cx).floating_mount_identity());
            self.dashboard_editor = Some(view.clone());
            view
        };
        let gesture = hash_dock::Gesture {
            source: receipt.native,
            foreground_authorized: true,
            visibility_revision: self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire),
        };
        let source = view.update(cx, |view, cx| {
            if view.busy || view.rehosting || !view.mounted(host.window_id(), false) {
                return None;
            }
            view.load_after_rehost = view.draft.is_none();
            view.settings_origin = Some(receipt);
            view.rehosting = true;
            cx.notify();
            Some(view.mount_receipt())
        });
        if let Some(source) = source {
            self.start_dashboard_editor_rehost(true, gesture, source, cx);
        }
    }

    pub(super) fn open_dashboard_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced()
            || window.has_active_dialog(cx)
            || !window.is_window_active()
        {
            return;
        }
        if let Some(view) = self
            .dashboard_editor
            .clone()
            .filter(|view| view.read(cx).open)
        {
            if view.read(cx).popout {
                if let Some(native) = self
                    .dashboard_editor_popup
                    .as_ref()
                    .and_then(|popup| popup.native)
                    && checked_hash_popup_visible(native)
                {
                    let _ = activate_native_window(native);
                }
                return;
            }
            let mount = view.read(cx).floating_mount_identity();
            self.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
            return;
        }
        let root = cx.entity().downgrade();
        let view = cx.new(|cx| Editor::new(root, window.window_handle(), self.native_window, cx));
        self.dashboard_editor = Some(view.clone());
        let mount = view.read(cx).floating_mount_identity();
        self.floating_workspace.mount(FLOATING_KEY, mount);
        self.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
        let key = UtilityToolKey::parse(HOST_KEY).ok();
        let prefers_popup = key.is_some_and(|key| {
            self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout)
        });
        if let Some(key) = key {
            let preferred = self
                .utility_size_store
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .preference(key);
            if let multi_launcher::settings::UtilitySizePreference::Preferred(size) = preferred {
                self.floating_workspace
                    .set_preferred_size(FLOATING_KEY, size);
            }
        }
        let weak = view.downgrade();
        window.defer(cx, move |window, cx| {
            let _ = weak.update(cx, |view, cx| {
                if prefers_popup && view.request_rehost(window, cx) {
                    view.load_after_rehost = true;
                } else {
                    view.load(window, cx);
                }
            });
        });
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{adjusted_coordinate, current_provider};
    use multi_launcher::plugin::Plugin;
    use multi_launcher::plugins::settings::SettingsPlugin;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn placement_adjustment_saturates_at_extreme_values() {
        assert_eq!(adjusted_coordinate(i32::MAX, 1, 0), i32::MAX);
        assert_eq!(adjusted_coordinate(i32::MIN, -1, 0), 0);
        assert_eq!(adjusted_coordinate(1, -1, 1), 1);
    }

    #[test]
    fn dashboard_editor_route_requires_exact_stock_provider_and_capability() {
        let row = SettingsPlugin.search("dashboard").pop().unwrap();
        let enabled = HashSet::from(["settings".to_owned()]);
        assert!(current_provider("dashboard", &row, Some(&enabled), None));
        assert!(!current_provider("settings", &row, Some(&enabled), None));
        assert!(!current_provider(
            "dashboard",
            &row,
            Some(&HashSet::new()),
            None
        ));
        assert!(!current_provider(
            "dashboard",
            &row,
            Some(&enabled),
            Some(&HashMap::from([("settings".into(), vec![])]))
        ));
        let mut forged = row.clone();
        forged.label.push('!');
        assert!(!current_provider(
            "dashboard",
            &forged,
            Some(&enabled),
            None
        ));
    }
}
