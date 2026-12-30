//! Screen Recorder setup hosts and one-shot handoff to the independent Recording controller.
use super::*;
use floating_workspace::{FloatingWindowKey, PointerKind};
use multi_launcher::{
    commands::RecordingCommand,
    plugin::Plugin,
    plugins::recording::RecordingPlugin,
    recording::{self, RecordingFormat, RecordingRequest},
};
use screen_recorder_setup::{
    ScreenRecorderSetup, ScreenRecorderSetupEvent, SetupDraft, SetupTarget, SetupTicket,
};
use utility_mount::{MountOwner, MountReceipt};

pub(super) const KEY: FloatingWindowKey = FloatingWindowKey::ScreenRecorderSetup;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 480.,
    height: 470.,
};
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 400.,
    height: 340.,
};
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 3840.,
    height: 2160.,
};

pub(super) fn current_row(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> Option<RecordingCommand> {
    let Command::Recording(command) = parse_action(action).ok()? else {
        return None;
    };
    search_providers::search_routed([&RecordingPlugin as &dyn Plugin], query, enabled, caps)
        .into_iter()
        .any(|(name, row)| name == "recording" && row == *action)
        .then_some(command)
}

pub(super) fn current_activation(
    origin: LauncherResultActivationOrigin,
    source: ActivationSource,
    query: &str,
    result: &LauncherSearchResult,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> Option<RecordingCommand> {
    if !matches!(
        (origin, source),
        (
            LauncherResultActivationOrigin::DeferredSearchEnter,
            ActivationSource::Enter
        ) | (
            LauncherResultActivationOrigin::ResultWidget,
            ActivationSource::Click | ActivationSource::Enter
        )
    ) || !matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "recording")
    {
        return None;
    }
    current_row(query, &result.action, enabled, caps)
}

#[derive(Default)]
pub(super) struct Host {
    owner: MountOwner,
    draft: SetupDraft,
    pub(super) view: Option<Entity<ScreenRecorderSetup>>,
    pub(super) popup: Option<utility_mount::UtilityPopup>,
    pub(super) retiring: Vec<RetiringHashWindow>,
    subscription: Option<Subscription>,
    picker: Option<Arc<AtomicBool>>,
    refreshing: bool,
}

impl Host {
    pub(super) fn blocks_close(&self, cx: &App) -> bool {
        self.picker.is_some() || self.refreshing
            || self.view.as_ref().is_some_and(|view| view.read(cx).blocks_escape(cx))
            || self.retiring.iter().any(|window| window.native_window.is_none_or(native_window_is_valid))
    }

    pub(super) fn retire(&mut self) {
        if let Some(live) = self.picker.take() {
            live.store(false, Ordering::Release);
        }
        self.refreshing = false;
        self.owner.retire();
        if let Some(popup) = self.popup.take() {
            self.retiring.push(RetiringHashWindow { window: popup.window, native_window: popup.native });
        }
        self.subscription = None;
        self.view = None;
    }

    fn settle(&mut self, live: &Arc<AtomicBool>) -> bool {
        if !self
            .picker
            .as_ref()
            .is_some_and(|current| Arc::ptr_eq(current, live))
        {
            return false;
        }
        self.picker = None;
        live.swap(false, Ordering::AcqRel)
    }
}

impl Drop for Host {
    fn drop(&mut self) {
        self.retire();
    }
}

struct OutputChoice {
    live: Arc<AtomicBool>,
    view: gpui::EntityId,
    ticket: SetupTicket,
    native: NativeWindow,
    visibility_revision: u64,
    request: RecordingRequest,
    target: SetupTarget,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RecorderEntry {
    Activity,
    Search(RecordingCommand),
}

impl RecorderEntry {
    fn allowed(self, search_available: bool) -> bool {
        self != Self::Search(RecordingCommand::Open) || search_available
    }
}

// A pending or uncertain membership write must not admit a new recorder.
// Stop and cleanup use their existing run receipts independently.
fn recording_membership_available(
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
    pending: Option<&str>,
    uncertain: bool,
) -> bool {
    !uncertain
        && pending != Some("recording")
        && enabled.is_none_or(|enabled| enabled.contains("recording"))
        && multi_launcher::settings::provider_search_capability_enabled(caps, "recording")
}

impl RootWindow {
    pub(super) fn recording_membership_blocked(&self, cx: &App) -> bool {
        // A mounted setup can contain unsaved choices. A retired popup or
        // in-flight native chooser must also settle before membership changes.
        self.screen_recorder.view.is_some()
            || self.screen_recorder.popup.is_some()
            || self.screen_recorder.blocks_close(cx)
            || self.recording.active()
    }

    fn recording_membership_available(&self) -> bool {
        !self.pending_search_save.pending_for("recording") && recording_membership_available(
            self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(),
            self.plugin_membership_pending.map(|plugin| plugin.id()),
            self.plugin_membership_uncertain,
        )
    }

    pub(super) fn sync_screen_recorder_mount(
        &mut self, cx: &mut Context<Self>,
    ) -> Option<floating_workspace::MountIdentity> {
        let view = self.screen_recorder.view.as_ref()?.read(cx);
        if view.popout { return None; }
        let mount = view.mount()?;
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount_at_initial_position(KEY, mount, Some((16., 16.)));
            self.seed_attached_utility_size(KEY, cx);
        }
        Some(mount)
    }

    pub(super) fn retire_screen_recorder_setup(&mut self, cx: &mut Context<Self>) {
        if let Some(view) = &self.screen_recorder.view {
            self.screen_recorder.draft = view.read(cx).draft();
        }
        self.screen_recorder.retire();
        self.floating_workspace.unmount(KEY);
    }

    pub(super) fn activate_screen_recorder(
        &mut self,
        command: RecordingCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.enter_recorder(RecorderEntry::Search(command), window, cx);
    }

    pub(super) fn reveal_activity_recorder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.enter_recorder(RecorderEntry::Activity, window, cx);
    }

    fn enter_recorder(&mut self, entry: RecorderEntry, window: &mut Window, cx: &mut Context<Self>) {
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
        if !entry.allowed(self.recording_membership_available()) {
            return;
        }
        if entry == RecorderEntry::Search(RecordingCommand::Stop) {
            self.launcher_search_error = self
                .recording
                .stop_from_search(self.launcher_results.generation)
                .err();
            cx.notify();
            return;
        }
        if self.screen_recorder.popup.is_some() {
            self.reveal_hosted_popup::<ScreenRecorderSetup>(window, cx);
            return;
        }
        if self.screen_recorder.blocks_close(cx) { return; }
        let fresh = self.screen_recorder.view.is_none();
        let view = if let Some(view) = &self.screen_recorder.view {
            view.clone()
        } else {
            let owner = self.screen_recorder.owner.clone();
            let root = cx.weak_entity();
            let admission = self.restart_admission.clone();
            let draft = self.screen_recorder.draft.clone();
            let view = cx.new(|cx| ScreenRecorderSetup::new(root, owner, admission, draft, window, cx));
            // The presenter survives a transfer. Resolve the event's window
            // at delivery and check its receipt again before any side effect.
            self.screen_recorder.subscription = Some(cx.subscribe(
                &view,
                |_, view, event: &ScreenRecorderSetupEvent, cx| {
                    let root = cx.weak_entity();
                    let host = view.read(cx).host_handle;
                    let view = view.clone();
                    let event = event.clone();
                    cx.defer(move |app| {
                        let _ = host.update(app, |_, window, app| {
                            let _ = root.update(app, |root, cx| {
                                root.handle_recorder_setup_event(&view, &event, window, cx);
                            });
                        });
                    });
                },
            ));
            self.screen_recorder.view = Some(view.clone());
            view
        };
        if self.sync_screen_recorder_mount(cx).is_none() { return; }
        self.floating_workspace.raise(KEY);
        self.shared_window_catalog()
            .window_catalog()
            .snapshot_and_refresh();
        self.publish_recorder_windows(window, cx);
        let displays = recording::enumerate_recording_displays();
        view.update(cx, |view, cx| view.apply_displays(displays, window, cx));
        let (active, message) = self.recording.setup_status();
        view.update(cx, |view, cx| {
            view.set_run_status(active, message, cx);
            view.focus_start(window, cx);
        });
        if fresh && UtilityToolKey::parse("screen-recording").ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout))
        {
            let view = view.downgrade();
            window.defer(cx, move |window, app| {
                let _ = view.update(app, |view, cx| view.request_rehost(window, cx));
            });
        }
        cx.notify();
    }

    pub(super) fn focus_screen_recorder(
        &self,
        resize: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = &self.screen_recorder.view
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

    fn close_screen_recorder(
        &mut self,
        receipt: &MountReceipt,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(view) = self.screen_recorder.view.as_ref() else {
            return false;
        };
        if !window.is_window_active() || window.has_active_prompt() || window.has_active_dialog(cx) {
            return false;
        }
        let presenter = view.read(cx);
        if !receipt.is_current()
            || !presenter.ticket().mount.matches(receipt)
            || self.screen_recorder.picker.is_some()
            || presenter.blocks_escape(cx)
            || !presenter.presentation_current(self, window, cx)
        {
            return false;
        }
        if presenter.popout {
            self.drain_host_geometry::<ScreenRecorderSetup>(cx, false);
            window.remove_window();
        } else {
            self.retire_screen_recorder_setup(cx);
            self.focus_focused_floating_window(window, cx);
        }
        cx.notify();
        true
    }

    pub(super) fn handle_screen_recorder_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        let Some(view) = self.screen_recorder.view.as_ref().map(|view| view.read(cx)) else {
            return false;
        };
        if !view.owns_focus(window, cx)
            || view.blocks_escape(cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        let receipt = view.ticket().mount;
        if !held && !self.pane_escape_latched {
            if !self.close_screen_recorder(&receipt, window, cx) {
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
    root.sync_screen_recorder_mount(cx)?;
    let key = KEY;
    let view = root.screen_recorder.view.as_ref()?;
    let state = view.read(cx);
    let receipt = state.ticket().mount;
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
    let title_text = "Screen Recorder";
    let focus = state.focus.clone();
    let resize_focus = state.resize_focus.clone();
    let title_drag = div()
        .id("screen-recorder-setup-title-drag")
        .flex()
        .flex_1()
        .h_full()
        .pl(px(28.0))
        .items_center()
        .justify_center()
        .child(
            Label::new(title_text)
                .id("screen-recorder-setup-title")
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
            Button::new("screen-recorder-setup-frame-close")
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
                        root.close_screen_recorder(&receipt, window, cx);
                    }
                })),
        );
    let resize_grip = div()
        .id("screen-recorder-setup-resize")
        .absolute()
        .bottom_0()
        .right_0()
        .size(px(20.0))
        .cursor(CursorStyle::ResizeUpLeftDownRight)
        .role(Role::Button)
        .aria_label(format!("Resize {title_text}"))
        .track_focus(&resize_focus)
        .tab_index(0)
        .key_context("ScreenRecorderSetupResize")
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
            "screen-recorder-setup-frame".into(),
            title_text,
            fitted.relative_to(root.root_scroll.bounds().origin),
            appearance::to_hsla(palette.panel_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .track_focus(&focus)
        .key_context("ScreenRecorderSetupPane")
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

impl RootWindow {
    fn recorder_host(&self, ticket: &SetupTicket, popout: bool) -> Option<NativeWindow> {
        if !ticket.mount.is_current() { return None; }
        if popout {
            self.screen_recorder.popup.as_ref()
                .filter(|popup| popup.window.window_id() == ticket.host)?.native
        } else {
            self.root_window.filter(|host| host.window_id() == ticket.host)?;
            self.native_window
        }
    }

    pub(super) fn publish_recorder_windows(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(view) = self.screen_recorder.view.clone() else {
            return;
        };
        let state = view.read(cx);
        let ticket = state.ticket();
        if self.screen_recorder.picker.is_some()
            || self.screen_recorder.refreshing || state.rehosting
            || self.restart_admission.is_fenced() || !ticket.mount.is_current()
        {
            return;
        }
        if state.popout && ticket.host != window.window_handle().window_id() {
            if !self.root_window.is_some_and(|root| root.window_id() == window.window_handle().window_id()) {
                return;
            }
            let host = state.host_handle;
            let root = cx.weak_entity();
            cx.defer(move |app| {
                if !ticket.mount.is_current() { return; }
                let _ = host.update(app, |_, window, app| {
                    let _ = root.update(app, |root, cx| root.publish_recorder_windows(window, cx));
                });
            });
            return;
        }
        if ticket.host != window.window_handle().window_id()
            || self.recorder_host(&ticket, state.popout) != state.native
            || checked_native_window(window).ok().flatten() != state.native
            || (!state.popout && !state.mount().is_some_and(|mount| self.floating_workspace.is_mounted(KEY, mount)))
        {
            return;
        }
        let prior_generation = ticket.catalog_generation;
        let refresh_pending = state.refresh_pending();
        // The existing Windows Search callback drives every publication. If a
        // newer generation arrives mid-read its own callback will deliver it.
        let catalog = self.shared_window_catalog();
        let catalog = catalog.window_catalog();
        let generation = catalog.generation();
        let rows = catalog.snapshot();
        if (generation != prior_generation || refresh_pending) && generation == catalog.generation() {
            view.update(cx, |view, cx| {
                view.apply_catalog(generation, rows, window, cx)
            });
        }
    }

    fn recorder_setup_current(
        &self,
        id: gpui::EntityId,
        ticket: &SetupTicket,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.screen_recorder.view.as_ref().is_some_and(|view| {
            let state = view.read(cx);
            view.entity_id() == id
                && state.accepts(ticket)
                && state.owns_focus(window, cx)
                && state.native.is_some()
                && state.presentation_current(self, window, cx)
        }) && ticket.host == window.window_handle().window_id()
            && !self.restart_admission.is_fenced()
            && window.is_window_active()
            && !window.has_active_prompt()
            && !window.has_active_dialog(cx)
            && self.recording_membership_available()
    }

    pub(super) fn recorder_screen_available(&self, cx: &App) -> bool {
        self.recording.can_start()
            && !self.screen_draw_host.is_busy()
            && !self.pinboard_host.is_busy()
            && self.ocr_session.is_none()
            && !self.color_pick.is_busy()
            && !self.screenshot_countdown.is_busy()
            && self.image_crop_screenshot.is_none()
            && !self.mkmacro_position_picker_active(cx)
            && !self
                .mkmacro_region_overlay
                .get()
                .is_some_and(|owner| owner.has_pending_selector())
            && multi_launcher::hotkey::launcher_invocation::exclusive_owners() == 0
    }

    fn handle_recorder_setup_event(
        &mut self,
        view: &Entity<ScreenRecorderSetup>,
        event: &ScreenRecorderSetupEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use ScreenRecorderSetupEvent::*;
        let ticket = match event {
            PickRegion { ticket } | ShowRegion { ticket } | RefreshWindows { ticket } | ChooseOutputAndRecord { ticket, .. } => ticket,
        };
        if self.screen_recorder.picker.is_some() || self.screen_recorder.refreshing {
            return;
        }
        let reject = |cx: &mut Context<Self>| {
            view.update(cx, |view, cx| {
                let message = Some("Activate Screen Recorder and try again.".to_owned());
                match event {
                    RefreshWindows { .. } => view.set_catalog_error(ticket, message, cx),
                    PickRegion { .. } => view.set_picker(ticket, false, message, cx),
                    ChooseOutputAndRecord { .. } => view.set_picker(ticket, false, message, cx),
                    ShowRegion { .. } => false,
                }
            });
        };
        let popout = view.read(cx).popout;
        let host_window = view.read(cx).host_handle;
        let (Some(permit), Some(native)) = (
            self.restart_admission.admit(),
            self.recorder_host(ticket, popout),
        ) else {
            reject(cx);
            return;
        };
        if !self.recorder_setup_current(view.entity_id(), ticket, window, cx) {
            reject(cx);
            return;
        }
        if let ShowRegion { ticket } = event {
            let Some((target, region)) = view.read(cx).region_preview_selection(ticket) else { return; };
            let visibility = self.root_visibility.request_revision.load(Ordering::Acquire);
            let result = if self.recorder_screen_available(cx) {
                validate_display_selection(&target, Some(region)).map(|()| region)
            } else {
                Err("Finish the current screen operation before showing a region.".into())
            };
            view.update(cx, |view, cx| view.show_region_preview(ticket, visibility, result, cx));
            return;
        }
        if let PickRegion { ticket } = event {
            let displays = view.read(cx).display_snapshot();
            let visibility_revision = self.root_visibility.request_revision.load(Ordering::Acquire);
            let operation = if self.recorder_screen_available(cx) {
                view.read(cx).display_bounds().ok_or_else(|| "No displays are available.".to_owned())
                    .and_then(|bounds| self.mkmacro_region_overlay.get_or_init(Default::default).begin_recording_selection(bounds))
            } else {
                Err("Finish the current screen operation before selecting a region.".into())
            };
            let operation = match operation {
                Ok(operation) => operation,
                Err(error) => {
                    view.update(cx, |view, cx| { view.set_picker(ticket, false, Some(error), cx); });
                    return;
                }
            };
            let ticket = ticket.clone();
            let view_id = view.entity_id();
            cx.spawn(async move |root, cx| {
                let _permit = permit;
                let mut revoked = false;
                loop {
                    let (owned, host_current) = root.update(cx, |root, cx| {
                        let owned = root.screen_recorder.view.as_ref().is_some_and(|view|
                            view.entity_id() == view_id && view.read(cx).accepts(&ticket));
                        let revision = root.root_visibility.request_revision.load(Ordering::Acquire);
                        let current_native = root.recorder_host(&ticket, popout);
                        let host_current = region_admission_current(visibility_revision, revision, &native, current_native.as_ref())
                            && native_window_is_valid(native)
                            // The selector itself owns foreground while the overlay is active.
                            && (if popout { checked_hash_popup_visible(native) }
                                else { json_utility::native_host_current(&root.root_visibility, visibility_revision, Some(native), false) })
                            && !root.restart_admission.is_fenced();
                        (owned, host_current)
                    }).unwrap_or((false, false));
                    revoked |= !owned || !host_current;
                    if revoked { operation.cancel(); }
                    if let Some(result) = operation.poll() {
                        let delivered = if !revoked {
                            host_window.update(cx, |_, window, app| {
                                let _ = root.update(app, |root, cx| {
                                    let revision = root.root_visibility.request_revision.load(Ordering::Acquire);
                                    let current_native = root.recorder_host(&ticket, popout);
                                    let valid = region_admission_current(visibility_revision, revision, &native, current_native.as_ref())
                                        && json_utility::native_host_current(&root.root_visibility, visibility_revision, Some(native), popout)
                                        && root.recorder_setup_current(view_id, &ticket, window, cx);
                                    if let Some(view) = root.screen_recorder.view.as_ref().filter(|v| v.entity_id() == view_id) {
                                        view.update(cx, |view, cx| {
                                            let result = if !valid {
                                                Ok(None)
                                            } else if recording::enumerate_recording_displays()
                                                .is_ok_and(|current| same_displays(&displays, &current))
                                            {
                                                result
                                            } else {
                                                Err("The display configuration changed. Refresh and select a region again.".into())
                                            };
                                            view.region_result(&ticket, result, window, cx);
                                        });
                                    }
                                });
                            }).is_ok()
                        } else { false };
                        if !delivered {
                            let _ = root.update(cx, |root, cx| {
                                if let Some(view) = root.screen_recorder.view.as_ref().filter(|v| v.entity_id() == view_id) {
                                    view.update(cx, |view, cx| { view.set_picker(&ticket, false, None, cx); });
                                }
                            });
                        }
                        break;
                    }
                    cx.background_executor().timer(std::time::Duration::from_millis(50)).await;
                }
            }).detach();
            return;
        }
        let catalog = self.shared_window_catalog();
        let ChooseOutputAndRecord {
            target,
            options,
            scale,
            ..
        } = event
        else {
            let ticket = ticket.clone();
            self.screen_recorder.refreshing = true;
            let task = cx.background_executor().spawn(async move {
                catalog
                    .window_catalog()
                    .refresh_and_wait(std::time::Duration::from_secs(5))
            });
            cx.spawn_in(window, async move |root, cx| {
                let result = task.await;
                let _ = root.update_in(cx, |root, window, cx| {
                    if !ticket.mount.is_current() || !root.screen_recorder.refreshing { return; }
                    root.screen_recorder.refreshing = false;
                    if root.recorder_host(&ticket, popout) != Some(native)
                        || checked_native_window(window).ok().flatten() != Some(native)
                    {
                        if let Some(view) = &root.screen_recorder.view {
                            view.update(cx, |view, cx| {
                                view.set_catalog_error(&ticket, Some("Recorder window changed. Refresh again.".into()), cx);
                            });
                        }
                        return;
                    }
                    if let Err(error) = result
                        && let Some(view) = &root.screen_recorder.view
                    {
                        view.update(cx, |view, cx| {
                            view.set_catalog_error(&ticket, Some(error.to_owned()), cx)
                        });
                    }
                    root.publish_recorder_windows(window, cx);
                    if let Some(view) = root.screen_recorder.view.as_ref() {
                        let displays = recording::enumerate_recording_displays();
                        view.update(cx, |view, cx| view.apply_displays(displays, window, cx));
                    }
                });
            })
            .detach();
            return;
        };
        let catalog = catalog.window_catalog();
        let request = if !view
            .read(cx)
            .accepts_output(ticket, target, *options, *scale)
        {
            Err("The recording setup changed. Choose the output again.".to_owned())
        } else if !self.recorder_screen_available(cx) {
            Err("Finish the current screen operation before choosing output.".to_owned())
        } else {
            match target {
                SetupTarget::Window(target) if target_current(catalog, ticket.catalog_generation, target) =>
                    recording::freeze_window_recording_request(catalog, target.hwnd, target.pid, *options, *scale),
                SetupTarget::Window(_) => Err("The window list changed. Refresh and select a window again.".into()),
                SetupTarget::Display { target, region } => {
                    validate_display_selection(target, *region)
                        .and_then(|()| recording::freeze_display_recording_request(target, *region, *options, *scale))
                }
            }
        };
        let request = match request {
            Ok(request) => request,
            Err(error) => {
                view.update(cx, |view, cx| {
                    view.set_picker(ticket, false, Some(error), cx)
                });
                self.publish_recorder_windows(window, cx);
                return;
            }
        };
        let visibility = self.root_visibility.clone();
        let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
        let live = Arc::new(AtomicBool::new(true));
        self.screen_recorder.picker = Some(live.clone());
        let receipt = OutputChoice {
            live: live.clone(),
            view: view.entity_id(),
            ticket: ticket.clone(),
            native,
            visibility_revision,
            request,
            target: target.clone(),
        };
        let extension = match options.format() { RecordingFormat::Gif => "gif", RecordingFormat::Mp4 => "mp4" };
        let picker = rfd::FileDialog::new()
            .set_parent(&*window)
            .add_filter(format!("{} recording", extension.to_ascii_uppercase()), &[extension])
            .set_file_name(format!("Recording.{extension}"));
        let admission = self.restart_admission.clone();
        let task = cx.background_executor().spawn(async move {
            (live.load(Ordering::Acquire)
                && !admission.is_fenced()
                && native_window_is_valid(native)
                && current_foreground_identity() == Some(native.identity)
                && json_utility::native_host_current(
                    &visibility,
                    visibility_revision,
                    Some(native),
                    popout,
                ))
            .then(|| picker.save_file())
            .flatten()
        });
        let root = cx.weak_entity();
        cx.spawn(async move |_, cx| {
            let selected = task.await;
            if let Some(root) = root.upgrade() {
                let _ = host_window.update(cx, |_, window, app| {
                    root.update(app, |root, cx| {
                        root.finish_recorder_output(receipt, selected, permit, window, cx)
                    });
                });
            }
        })
        .detach();
    }

    fn finish_recorder_output(
        &mut self,
        receipt: OutputChoice,
        path: Option<std::path::PathBuf>,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.screen_recorder.settle(&receipt.live) {
            return;
        }
        let Some(view) = self
            .screen_recorder
            .view
            .clone()
            .filter(|view| view.entity_id() == receipt.view)
        else {
            return;
        };
        let current = self.recorder_host(&receipt.ticket, view.read(cx).popout) == Some(receipt.native)
            && self
                .root_visibility
                .request_revision
                .load(Ordering::Acquire)
                == receipt.visibility_revision
            && self.recorder_setup_current(receipt.view, &receipt.ticket, window, cx)
            && view.read(cx).accepts_output(
                &receipt.ticket,
                &receipt.target,
                receipt.request.options(),
                receipt.request.scale(),
            )
            && self.recorder_screen_available(cx);
        let accepted = checked_output(path, current, || {
            match &receipt.target {
                SetupTarget::Window(target) => {
                    let catalog = self.shared_window_catalog();
                    if !target_current(catalog.window_catalog(), receipt.ticket.catalog_generation, target) {
                        return Err("The selected window changed. Refresh and select it again.".into());
                    }
                    recording::revalidate_window_recording_request(&receipt.request)
                }
                SetupTarget::Display { target, region } => {
                    validate_display_selection(target, *region)?;
                    recording::revalidate_display_recording_request(&receipt.request)
                }
            }
        });
        let message = match accepted {
            Ok(Some(path)) => self
                .start_recording(receipt.request, path, permit, cx)
                .err(),
            Ok(None) => None,
            Err(error) => Some(error),
        };
        let (active, outcome) = self.recording.setup_status();
        view.update(cx, |view, cx| {
            view.set_picker(&receipt.ticket, false, message, cx);
            view.set_run_status(active, outcome, cx);
        });
        self.publish_recorder_windows(window, cx);
    }
}

fn target_current(
    catalog: &multi_launcher::window_catalog::WindowCatalog,
    generation: u64,
    target: &multi_launcher::window_catalog::WindowTargetIdentity,
) -> bool {
    // Catalog rows intentionally omit process path and class. Compare like
    // snapshots here. The recording engine checks live PID, thread and bounds.
    generation == catalog.generation()
        && catalog
            .snapshot()
            .iter()
            .any(|window| target.matches(window))
        && generation == catalog.generation()
}

fn same_displays(
    before: &[recording::RecordingDisplayTarget],
    after: &[recording::RecordingDisplayTarget],
) -> bool {
    before.len() == after.len() && before.iter().all(|display| after.contains(display))
}

fn region_admission_current<T: PartialEq>(
    admitted_revision: u64,
    current_revision: u64,
    native: &T,
    current_native: Option<&T>,
) -> bool {
    admitted_revision == current_revision && current_native == Some(native)
}

fn validate_display_selection(
    target: &recording::CaptureTarget,
    region: Option<multi_launcher::mkmacro::ScreenRect>,
) -> Result<(), String> {
    let displays = recording::enumerate_recording_displays()?;
    if !displays.iter().any(|display| &display.target == target) {
        return Err("The selected display changed. Refresh and select it again.".into());
    }
    if let Some(region) = region {
        let mut matching = displays.iter().filter(|display| display.target.target_bounds().contains(region));
        if !matching.next().is_some_and(|display| &display.target == target) || matching.next().is_some() {
            return Err("The selected region must lie on exactly one display.".into());
        }
    }
    Ok(())
}

fn checked_output(
    path: Option<std::path::PathBuf>,
    current: bool,
    validate: impl FnOnce() -> Result<(), String>,
) -> Result<Option<std::path::PathBuf>, String> {
    let Some(path) = path else { return Ok(None) };
    if !current {
        return Err("The recorder setup changed. No recording started.".into());
    }
    validate()?;
    Ok(Some(path))
}

#[cfg(test)]
mod tests {
    use super::{Host, checked_output, recording_membership_available, region_admission_current};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };
    use std::collections::{HashMap, HashSet};

    #[test]
    fn quick_tool_click_uses_the_current_recording_opener() {
        use super::super::{ActivationSource, LauncherResultActivationOrigin, LauncherResultOrigin, LauncherSearchResult};
        use super::{Plugin, RecordingCommand, RecordingPlugin, current_activation};
        let enabled = HashSet::from(["recording".into()]);
        let result = LauncherSearchResult { action: RecordingPlugin.search("record").remove(0),
            origin: LauncherResultOrigin::Provider("recording".into()), display_label: None, hide_description: false };
        let click = |result: &LauncherSearchResult, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>| {
            current_activation(LauncherResultActivationOrigin::ResultWidget, ActivationSource::Click, "record", result, enabled, caps)
        };
        assert_eq!(click(&result, Some(&enabled), None), Some(RecordingCommand::Open));
        assert_eq!(click(&result, Some(&HashSet::new()), None), None);
        let disabled = HashMap::from([("recording".into(), Vec::new())]);
        assert_eq!(click(&result, Some(&enabled), Some(&disabled)), None);
        let mut saved = result.clone();
        saved.origin = LauncherResultOrigin::Saved;
        assert_eq!(click(&saved, Some(&enabled), None), None);
    }

    #[test]
    fn recording_membership_blocks_new_work_during_changes_or_uncertainty() {
        use super::{RecorderEntry, RecordingCommand};
        let enabled = HashSet::from(["recording".to_owned()]);
        let disabled = HashSet::new();
        let caps = HashMap::from([("recording".to_owned(), Vec::new())]);
        assert!(recording_membership_available(None, None, None, false));
        assert!(recording_membership_available(Some(&enabled), None, Some("other"), false));
        assert!(!recording_membership_available(Some(&disabled), None, None, false));
        assert!(!recording_membership_available(Some(&enabled), Some(&caps), None, false));
        let unavailable = recording_membership_available(Some(&enabled), Some(&caps), None, false);
        assert!(RecorderEntry::Activity.allowed(unavailable));
        assert!(RecorderEntry::Search(RecordingCommand::Stop).allowed(unavailable));
        assert!(!RecorderEntry::Search(RecordingCommand::Open).allowed(unavailable));
        assert!(!recording_membership_available(Some(&enabled), None, Some("recording"), false));
        assert!(!recording_membership_available(Some(&enabled), None, None, true));
    }

    #[test]
    fn recorder_chooser_cancel_and_stale_returns_do_not_validate_or_start_output() {
        assert_eq!(checked_output(None, true, || panic!("cancelled")), Ok(None));
        let path = || Some(std::path::PathBuf::from("unused.gif"));
        assert!(
            checked_output(path(), false, || panic!("stale"))
                .unwrap_err()
                .contains("No recording")
        );
        assert_eq!(
            checked_output(path(), true, || Err("Target changed".into())),
            Err("Target changed".into())
        );
        assert_eq!(checked_output(path(), true, || Ok(())), Ok(path()));
    }

    #[test]
    fn region_result_cannot_cross_visibility_or_native_host_changes() {
        assert!(region_admission_current(7, 7, &11, Some(&11)));
        // A hide and subsequent reactivation advances the visibility revision.
        assert!(!region_admission_current(7, 9, &11, Some(&11)));
        assert!(!region_admission_current(7, 7, &11, Some(&12)));
        assert!(!region_admission_current(7, 7, &11, None));
    }

    #[test]
    fn recorder_chooser_retirement_and_duplicate_delivery_cannot_claim_a_new_owner() {
        let mut host = Host::default();
        let first = Arc::new(AtomicBool::new(true));
        host.picker = Some(first.clone());
        let mount = host.owner.attach();
        host.retire();
        assert!(!mount.is_current());
        assert!(!first.load(Ordering::Acquire));
        let second = Arc::new(AtomicBool::new(true));
        host.picker = Some(second.clone());
        assert!(!host.settle(&first));
        assert!(host.settle(&second));
        assert!(!host.settle(&second));
    }
}
