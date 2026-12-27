//! Attached master-output control. Endpoint authority remains in the shared Windows owner.
use super::*;
use floating_workspace::{FloatingWindowKey, PointerKind};
use gpui_kit::component::notification::{Notification, NotificationDelivery};
use multi_launcher::{
    actions::system::master_volume::{self, MasterAck, MasterSnapshot, VolumeError},
    actions::system::session_volume::{self, SessionAction, SessionRequest, SessionScan, SessionSnapshot},
    commands::SystemCommand,
    plugin::Plugin,
    plugins::volume::VolumeDialogPlugin,
};
use utility_mount::{MountOwner, MountReceipt};
use volume::{
    MasterReadReason, MasterReadout, VolumeActionReceipt, VolumeDraftState, VolumePanel,
    VolumePanelEvent,
};
mod worker;
pub(super) use worker::Lifetime;
use worker::Outcome;
pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::Volume;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 480.,
    height: 240.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.,
    height: 200.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 3840.,
    height: 2160.,
};

pub(super) fn current_row(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    action.args.is_none()
        && matches!(
            parse_action(action),
            Ok(Command::System(SystemCommand::VolumeDialog))
        )
        && search_providers::search_routed(
            [&VolumeDialogPlugin as &dyn Plugin],
            query,
            enabled,
            capabilities,
        )
        .into_iter()
        .any(|(name, row)| name == "volume" && row == *action)
}

pub(super) fn current_activation(
    origin: LauncherResultActivationOrigin,
    source: ActivationSource,
    query: &str,
    result: &LauncherSearchResult,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    if !matches!(
        (origin, source),
        (
            LauncherResultActivationOrigin::DeferredSearchEnter,
            ActivationSource::Enter
        ) | (
            LauncherResultActivationOrigin::ResultWidget,
            ActivationSource::Click | ActivationSource::Enter
        )
    ) {
        return false;
    }
    let LauncherResultOrigin::Provider(provider) = &result.origin else {
        return false;
    };
    provider == "volume" && current_row(query, &result.action, enabled, capabilities)
}

pub(super) struct Host {
    owner: MountOwner,
    lifetime: Lifetime,
    subscription: Option<Subscription>,
    focus_guard: Option<Subscription>,
    driver: Option<gpui::Task<()>>,
    pub(super) view: Option<Entity<VolumePanel>>,
    endpoint: Option<MasterSnapshot>,
    publication: u64,
    diagnostic: Option<String>,
    sessions: Vec<SessionSnapshot>,
    session_generation: u64,
    session_lease: Option<Arc<AtomicBool>>,
}

impl Host {
    pub(super) fn new(lifetime: Lifetime) -> Self {
        Self {
            owner: MountOwner::default(),
            lifetime,
            subscription: None,
            focus_guard: None,
            driver: None,
            view: None,
            endpoint: None,
            publication: 0,
            diagnostic: None,
            sessions: Vec::new(),
            session_generation: 0,
            session_lease: None,
        }
    }
    pub(super) fn active(&self) -> bool {
        self.lifetime.active()
    }
    pub(super) fn retire(&mut self) {
        self.revoke_session_effects();
        self.lifetime.request_shutdown();
        self.owner.retire();
        self.subscription = None;
        self.focus_guard = None;
        self.view = None;
        self.endpoint = None;
        self.diagnostic = None;
        self.sessions.clear();
        self.session_generation = 0;
    }
    /// Revokes a session write even after the UI admission decision, until
    /// the service claims the exact live session immediately before writing.
    pub(super) fn revoke_session_effects(&self) {
        if let Some(lease) = &self.session_lease { lease.store(false, Ordering::Release); }
    }
    fn publish(&mut self, result: Result<MasterSnapshot, VolumeError>) -> MasterReadout {
        self.publication = self.publication.wrapping_add(1).max(1);
        let mut diagnostic = self.diagnostic.take();
        self.endpoint = match result {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                diagnostic = Some(match diagnostic {
                    Some(message) => format!("{message} {error}"),
                    None => error.to_string(),
                });
                None
            }
        };
        MasterReadout {
            endpoint_revision: self.publication,
            current_percent: self.endpoint.as_ref().map(MasterSnapshot::percent),
            diagnostic,
        }
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.retire();
        self.lifetime.wake.close();
    }
}

fn receipt(event: &VolumePanelEvent) -> &VolumeActionReceipt {
    match event {
        VolumePanelEvent::ReadMaster { receipt, .. }
        | VolumePanelEvent::SetMaster { receipt, .. }
        | VolumePanelEvent::ReadSessions { receipt, .. }
        | VolumePanelEvent::Session { receipt, .. }
        | VolumePanelEvent::Cancel { receipt } => receipt,
    }
}

fn read_sessions() -> Result<SessionScan, String> {
    #[cfg(windows)]
    { session_volume::read_default() }
    #[cfg(not(windows))]
    { Err("Application volume is unavailable on this platform.".into()) }
}

fn set_session(request: &SessionRequest, claim: impl FnOnce() -> bool) -> Result<SessionSnapshot, String> {
    #[cfg(windows)]
    { session_volume::set_checked(request, claim) }
    #[cfg(not(windows))]
    { let _ = (request, claim); Err("Application volume is unavailable on this platform.".into()) }
}

fn allowed_set(
    receipt: &VolumeActionReceipt,
    publication: u64,
    percent: u8,
    draft_at_submit: u8,
) -> bool {
    receipt.mount.is_current()
        && receipt.endpoint_revision == Some(publication)
        && publication != 0
        && percent == draft_at_submit
        && percent <= 100
}

fn current_session_row<T: PartialEq>(generation: u64, published: u64, rows: &[T], row: &T) -> bool {
    generation != 0 && generation == published && rows.iter().any(|current| current == row)
}

fn session_write_current(lease: &AtomicBool, mount: &MountReceipt, host_current: impl FnOnce() -> bool) -> bool {
    lease.load(Ordering::Acquire) && mount.is_current() && host_current()
        && mount.is_current() && lease.load(Ordering::Acquire)
}

impl RootWindow {
    fn ensure_volume_driver(&mut self, cx: &mut Context<Self>) {
        if self.volume.driver.is_some() {
            return;
        }
        let Some(host) = self.root_window else { return };
        let lifetime = self.volume.lifetime.clone();
        self.volume.driver = Some(cx.spawn(async move |root, cx| {
            while lifetime.wake.wait().await {
                let Some(root) = root.upgrade() else {
                    lifetime.request_shutdown();
                    break;
                };
                if let Some(decision) = lifetime.approval() {
                    if update_kit_window_content(host, &root, cx, |root, window, cx| {
                        let current = root.volume_event_current(&decision.event, window, cx);
                        decision.settle(&root.restart_admission, current);
                    })
                    .is_err()
                    {
                        lifetime.request_shutdown();
                    }
                }
                if let Some(job) = lifetime.take_finished() {
                    let (event, outcome, _permit) = job.join();
                    let _ = update_kit_window_content(host, &root, cx, |root, window, cx| {
                        root.volume_completed(event, outcome, window, cx);
                    });
                } else if lifetime.terminal() {
                    // The final wake precedes the thread's is_finished flag.
                    cx.background_executor()
                        .timer(Duration::from_millis(1))
                        .await;
                    lifetime.wake.notify();
                }
            }
        }));
    }

    fn volume_event_current(
        &self,
        event: &VolumePanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = &self.volume.view else {
            return false;
        };
        let ticket = receipt(event);
        let panel = view.read(cx);
        if !panel.accepts_event(event)
            || ticket.host != window.window_handle().window_id()
            || !self
                .root_window
                .is_some_and(|host| host.window_id() == ticket.host)
            || !panel
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
            || self.restart_admission.is_fenced()
        {
            return false;
        }
        if !matches!(event, VolumePanelEvent::Cancel { .. })
            && (!self
                .enabled_plugins
                .as_ref()
                .is_none_or(|enabled| enabled.contains("volume"))
                || self
                    .plugin_membership_pending
                    .is_some_and(|plugin| plugin.id() == "volume")
                || !multi_launcher::settings::provider_search_capability_enabled(
                    self.enabled_capabilities.as_ref(),
                    "volume",
                ))
        {
            return false;
        }
        match event {
            VolumePanelEvent::ReadMaster { .. } | VolumePanelEvent::ReadSessions { .. } => return true,
            VolumePanelEvent::SetMaster {
                percent,
                draft_at_submit,
                ..
            } => {
                if self.volume.endpoint.is_none()
                    || panel.draft().level != *draft_at_submit
                    || !allowed_set(ticket, self.volume.publication, *percent, *draft_at_submit)
                {
                    return false;
                }
            }
            VolumePanelEvent::Session { generation, row, action, .. } => {
                if !current_session_row(*generation, self.volume.session_generation, &self.volume.sessions, row)
                    || row.request(*action).is_err() {
                    return false;
                }
            }
            VolumePanelEvent::Cancel { .. } => {}
        }
        self.floating_workspace.focused_window() == Some(KEY)
            && self.floating_workspace_host_is_current()
            && checked_native_window(window).ok().flatten() == self.native_window
            && panel.owns_focus(window, cx)
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
    }

    fn volume_event(
        &mut self,
        view: &Entity<VolumePanel>,
        event: &VolumePanelEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.volume.view.as_ref() != Some(view) || !view.read(cx).accepts_event(event) {
            return;
        }
        let ticket = receipt(event);
        let current = self.volume_event_current(event, window, cx);
        if let VolumePanelEvent::Cancel { .. } = event {
            if !current || !self.close_volume(&ticket.mount, window, cx) {
                view.update(cx, |panel, cx| {
                    panel.reject(ticket, "Activate Volume to cancel this request.".into(), cx)
                });
            }
            return;
        }
        if self.volume.active() {
            return;
        }
        let result = if current && let Some(permit) = self.restart_admission.admit() {
            self.begin_volume_work(event, permit, window, cx)
        } else {
            Err("Activate Volume and try again.".to_owned())
        };
        if let Err(error) = result {
            view.update(cx, |panel, cx| panel.reject(ticket, error, cx));
        }
    }

    fn begin_volume_work(
        &mut self,
        event: &VolumePanelEvent,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let lifetime = &self.volume.lifetime;
        let mount = receipt(event).mount.clone();
        match event {
            VolumePanelEvent::ReadMaster { reason, .. } => {
                if *reason == MasterReadReason::Initial {
                    self.volume.diagnostic = None;
                }
                lifetime.start(event.clone(), permit, move |_| {
                    Outcome::Read(if mount.is_current() {
                        master_volume::read_default()
                    } else {
                        Err(VolumeError::Cancelled)
                    })
                })?;
            }
            VolumePanelEvent::SetMaster { percent, .. } => {
                let request = self
                    .volume
                    .endpoint
                    .as_ref()
                    .ok_or("Reload the output level.")?
                    .request(*percent)
                    .map_err(|e| e.to_string())?;
                let native = self
                    .native_window
                    .ok_or("The launcher is no longer available.")?;
                let focus = window.focused(cx).ok_or("Activate Volume and try again.")?;
                let visibility = self.root_visibility.clone();
                let revision = visibility.request_revision.load(Ordering::Acquire);
                let gate = lifetime.start(event.clone(), permit, move |approval| {
                    if !approval.await_admission() {
                        return Outcome::Set(Err(VolumeError::Cancelled));
                    }
                    // Resolve and revalidate the default endpoint after UI
                    // admission. No UI round trip separates it from the write.
                    Outcome::Set(master_volume::set_checked(&request, || {
                        json_utility::native_host_current(
                            &visibility,
                            revision,
                            Some(native),
                            false,
                        ) && native_window_is_valid(native)
                            && current_foreground_identity() == Some(native.identity)
                    }))
                })?;
                let blur = gate.clone();
                let blur = cx.on_blur(&focus, window, move |_, _, _| {
                    blur.revoke_pending();
                });
                let inactive = cx.observe_window_activation(window, move |_, window, _| {
                    if !window.is_window_active() {
                        gate.revoke_pending();
                    }
                });
                self.volume.focus_guard = Some(Subscription::join(blur, inactive));
            }
            VolumePanelEvent::ReadSessions { .. } => {
                lifetime.start(event.clone(), permit, move |_| Outcome::Sessions(if mount.is_current() {
                    read_sessions()
                } else { Err("Volume closed.".into()) }))?;
            }
            VolumePanelEvent::Session { row, action, .. } => {
                let request = row.request(*action)?;
                let native = self.native_window.ok_or("The launcher is no longer available.")?;
                let focus = window.focused(cx).ok_or("Activate Volume and try again.")?;
                let visibility = self.root_visibility.clone();
                let revision = visibility.request_revision.load(Ordering::Acquire);
                let lease = Arc::new(AtomicBool::new(true));
                let worker_lease = lease.clone();
                let session_mount = mount.clone();
                let gate = lifetime.start(event.clone(), permit, move |approval| {
                    if !approval.await_admission() {
                        return Outcome::Session(Err("Volume request cancelled.".into()));
                    }
                    Outcome::Session(set_session(&request, || {
                        session_write_current(&worker_lease, &session_mount, || {
                            json_utility::native_host_current(&visibility, revision, Some(native), false)
                                && native_window_is_valid(native)
                                && current_foreground_identity() == Some(native.identity)
                        })
                    }))
                })?;
                self.volume.session_lease = Some(lease.clone());
                let blur = gate.clone();
                let blur = cx.on_blur(&focus, window, move |_, _, _| {
                    lease.store(false, Ordering::Release);
                    blur.revoke_pending();
                });
                let inactive_lease = self.volume.session_lease.as_ref().unwrap().clone();
                let inactive = cx.observe_window_activation(window, move |_, window, _| {
                    if !window.is_window_active() {
                        inactive_lease.store(false, Ordering::Release);
                        gate.revoke_pending();
                    }
                });
                self.volume.focus_guard = Some(Subscription::join(blur, inactive));
            }
            VolumePanelEvent::Cancel { .. } => {
                return Err("The volume request was cancelled.".into());
            }
        }
        Ok(())
    }

    fn volume_completed(
        &mut self,
        event: VolumePanelEvent,
        outcome: Outcome,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.volume.focus_guard = None;
        self.volume.session_lease = None;
        let ticket = receipt(&event);
        let view = self.volume.view.clone();
        let current = view.as_ref().is_some_and(|view| {
            view.read(cx).accepts_event(&event)
                && view
                    .read(cx)
                    .mount()
                    .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
                && ticket.host == window.window_handle().window_id()
        });
        if let Outcome::Set(result) = &outcome {
            let notice = match result {
                Ok(ack) => Some(Notification::success(format!(
                    "Master volume set to {}%.",
                    ack.observed.percent()
                ))),
                Err(VolumeError::Cancelled) if !current => None,
                Err(error) if !current => Some(Notification::error(error.to_string())),
                _ => None,
            };
            if let Some(notice) = notice {
                window.push_notification(notice.delivery(NotificationDelivery::InApp), cx);
            }
        }
        let Some(view) = view else { return };
        if !current {
            // A true close may have been followed by a new mount before this
            // exact worker retired. Never project its reply onto that mount.
            if !ticket.mount.is_current() && !self.restart_admission.is_fenced() {
                view.update(cx, |panel, cx| panel.request_initial_read(cx));
            }
            return;
        }
        match outcome {
            Outcome::Read(result) => {
                let readout = self.volume.publish(result);
                view.update(cx, |panel, cx| {
                    if panel.apply_readout(ticket, readout, cx) { panel.request_sessions(cx); }
                });
            }
            Outcome::Sessions(result) => {
                self.volume.session_generation = match &event {
                    VolumePanelEvent::ReadSessions { generation, .. } => *generation,
                    _ => 0,
                };
                self.volume.sessions = result.as_ref().map(|scan| scan.rows.clone()).unwrap_or_default();
                view.update(cx, |panel, cx| panel.apply_sessions(&event, result, cx));
            }
            Outcome::Session(result) => {
                if let (VolumePanelEvent::Session { row, .. }, Ok(observed)) = (&event, &result) {
                    if let Some(current) = self.volume.sessions.iter_mut().find(|r| **r == *row) {
                        if current.same_session(observed) { *current = observed.clone(); }
                    }
                } else {
                    self.volume.sessions.clear();
                }
                view.update(cx, |panel, cx| panel.apply_session(&event, result, cx));
            }
            Outcome::Set(Ok(ack)) => {
                let readout = self.volume.publish(Ok(ack.observed));
                let accepted = view.update(cx, |panel, cx| {
                    panel.apply_ack(ticket, ack.requested, readout, cx)
                });
                if accepted
                    && self.floating_workspace.focused_window() == Some(KEY)
                    && view.read(cx).owns_focus(window, cx)
                {
                    self.close_volume(&ticket.mount, window, cx);
                }
            }
            Outcome::Set(Err(error)) => {
                let reload = matches!(
                    error,
                    VolumeError::EndpointChanged
                        | VolumeError::ReadbackUnknown(_)
                        | VolumeError::WriteFailed(_)
                        | VolumeError::Unavailable(_)
                );
                if reload {
                    self.volume.endpoint = None;
                    self.volume.diagnostic = Some(error.to_string());
                }
                view.update(cx, |panel, cx| {
                    panel.apply_set_failure(ticket, error.to_string(), reload, cx)
                });
            }
        }
    }
}

impl RootWindow {
    pub(super) fn open_volume(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.floating_workspace_host_is_current()
            || self
                .root_window
                .is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return;
        }
        let Some(_permit) = self.restart_admission.admit() else {
            return;
        };
        let fresh = self.volume.view.is_none();
        self.launcher_search_error = None;
        let view = if let Some(view) = &self.volume.view {
            view.clone()
        } else {
            let receipt = self.volume.owner.attach();
            let root = cx.weak_entity();
            let view = cx.new(|cx| {
                VolumePanel::new(root, receipt, VolumeDraftState::default(), None, window, cx)
            });
            self.volume.subscription = Some(cx.subscribe_in(
                &view,
                window,
                |root, view, event: &VolumePanelEvent, window, cx| {
                    root.volume_event(view, event, window, cx);
                },
            ));
            self.volume.view = Some(view.clone());
            view
        };
        let Some(mount) = view.read(cx).mount() else {
            return;
        };
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace
                .mount_at_initial_position(KEY, mount, Some((16., 16.)));
            self.seed_attached_utility_size(KEY, cx);
        }
        self.floating_workspace.raise(KEY);
        if fresh {
            self.ensure_volume_driver(cx);
            if !self.volume.active() {
                view.update(cx, |panel, cx| panel.request_initial_read(cx));
            }
        }
        view.update(cx, |view, cx| view.focus_start(window, cx));
        cx.notify();
    }

    pub(super) fn focus_volume(&self, resize: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(view) = &self.volume.view
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
        {
            view.update(cx, |view, cx| {
                if resize {
                    view.resize_focus.focus(window, cx);
                } else if !view.owns_focus(window, cx) {
                    view.focus_start(window, cx);
                }
            });
        }
    }

    fn close_volume(
        &mut self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.volume.view.as_ref() else {
            return false;
        };
        let presenter = view.read(cx);

        if !receipt.is_current()
            || !presenter.mount.matches(receipt)
            || presenter.host != window.window_handle().window_id()
            || !presenter
                .mount()
                .is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount))
            || !self.floating_workspace_host_is_current()
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.external_owner_is_current(window.focused(cx).as_ref(), window, cx)
        {
            return false;
        }
        self.volume.retire();
        self.floating_workspace.unmount(KEY);
        self.focus_focused_floating_window(window, cx);
        cx.notify();
        true
    }

    pub(super) fn handle_volume_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(view) = self.volume.view.as_ref().map(|view| view.read(cx)) else {
            return false;
        };
        if !view.owns_focus(window, cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        let receipt = view.mount.clone();
        if !held && !self.pane_escape_latched {
            if !self.close_volume(&receipt, window, cx) {
                return false;
            }
            self.pane_escape_latched = true;
        }
        window.prevent_default();
        true
    }
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let key = KEY;
    let view = root.volume.view.as_ref()?;
    let state = view.read(cx);
    let receipt = state.mount.clone();
    let mount = state.mount()?;
    if !root.floating_workspace.is_mounted(key, mount) {
        return None;
    }
    let (_, _, preferred) = root.floating_workspace_size_policy(key, cx)?;
    let fitted =
        root.floating_workspace
            .fitted_rect(key, preferred, root.floating_move_viewport(key))?;
    let movement = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Move)?;
    let resize = root
        .floating_workspace
        .reserve_capture(key, mount, PointerKind::Resize)?;
    let focused = root.floating_workspace.focused_window() == Some(key);
    let title_text = "Volume";
    let resize_focus = state.resize_focus.clone();
    let title_drag = div()
        .id("volume-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(title_text)
                .id("volume-title")
                .text_size(px(metrics.heading_text_size)),
        );
    let title = div()
        .flex()
        .flex_shrink_0()
        .h(px(42.0))
        .items_center()
        .px_2()
        .bg(appearance::to_hsla(if focused {
            palette.control_active_fill
        } else {
            palette.panel_surface
        }))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(floating_workspace::pointer_region(
            title_drag, movement, fitted, cx,
        ))
        .child(
            Button::new("volume-frame-close")
                .small()
                .ghost()
                .w(px(28.0))
                .h(px(28.0))
                .px_0()
                .label("×")
                .accessibility_label(format!("Close {title_text}"))
                .tab_stop(false)
                .on_click(cx.listener(move |root, _, window, cx| {
                    if root.floating_workspace_mount_is_current(key, mount, cx) {
                        root.close_volume(&receipt, window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("volume-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title_text}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("VolumeResize")
        .child(Label::new("↘"))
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
        }));
    let body = div()
        .relative()
        .flex()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .child(view.clone())
        .child(floating_workspace::pointer_region(
            resize_grip,
            resize,
            fitted,
            cx,
        ));
    Some(
        floating_workspace::floating_frame(
            "volume-frame".into(),
            title_text,
            fitted.relative_to(root.root_scroll.bounds().origin),
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .key_context("VolumePane")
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
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    key,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .into_any_element(),
    )
}

#[cfg(test)]
mod session_tests {
    use super::{current_session_row, session_write_current, MountOwner, SessionAction};
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Clone, PartialEq, Eq)]
    struct FakeRow {
        endpoint: u64,
        instance: u64,
        pid: u32,
        birth: u64,
        level: u8,
        muted: Option<bool>,
    }

    #[::core::prelude::v1::test]
    fn publication_requires_exact_session_and_basis() {
        let row = FakeRow { endpoint: 1, instance: 2, pid: 3, birth: 4, level: 50, muted: Some(false) };
        let mut other = row.clone();
        other.instance = 5;
        let rows = vec![row.clone(), other.clone()];
        assert!(current_session_row(7, 7, &rows, &row));
        assert!(current_session_row(7, 7, &rows, &other));
        assert!(!current_session_row(6, 7, &rows, &row));
        assert!(!current_session_row(0, 0, &rows, &row));
        for changed in [
            FakeRow { endpoint: 9, ..row.clone() },
            FakeRow { birth: 9, ..row.clone() },
            FakeRow { level: 9, ..row.clone() },
            FakeRow { muted: None, ..row.clone() },
        ] {
            assert!(!current_session_row(7, 7, &rows, &changed));
        }
        assert_ne!(SessionAction::Mute(true), SessionAction::Level(50));
    }

    #[::core::prelude::v1::test]
    fn write_claim_rechecks_lease_and_mount_after_host_check() {
        let owner = MountOwner::default();
        let mount = owner.attach();
        let lease = AtomicBool::new(true);
        assert!(session_write_current(&lease, &mount, || true));
        assert!(!session_write_current(&lease, &mount, || false));
        assert!(!session_write_current(&lease, &mount, || {
            lease.store(false, Ordering::Release);
            true
        }));
        lease.store(true, Ordering::Release);
        assert!(!session_write_current(&lease, &mount, || { owner.retire(); true }));
    }
}
