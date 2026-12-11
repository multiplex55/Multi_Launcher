//! Passive, attached presentation for the latest completed Timer/Alarm.
use super::*;
use multi_launcher::plugins::timer_session::{CompletionRead, TimerSession};

pub(super) const KEY: floating_workspace::FloatingWindowKey =
    floating_workspace::FloatingWindowKey::TimerFinished;

const SESSION_EPOCH: u64 = 1;
const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 340.0,
    height: 108.0,
};
const TITLE_HEIGHT: f32 = 43.0;
const BODY_INSET: f32 = 8.0;

struct Alert {
    revision: u64,
    message: String,
    scroll: ScrollHandle,
}

struct FocusOrigin {
    focus: Option<FocusHandle>,
    owner: Option<(
        floating_workspace::FloatingWindowKey,
        floating_workspace::MountIdentity,
    )>,
    search: bool,
    window: WindowId,
    native: Option<NativeWindow>,
    visibility_revision: u64,
}

struct RecentProjection {
    session: std::sync::Weak<TimerSession>,
    messages: Arc<[String]>,
}

#[derive(Default)]
pub(super) struct State {
    current: Option<Alert>,
    capability_enabled: bool,
    recent_limit: Option<usize>,
    recent: Option<RecentProjection>,
    revision: u64,
    focus: Option<FocusHandle>,
    focus_origin: Option<FocusOrigin>,
}

impl State {
    /// Store only the newest finished item from the drained batch.
    pub(super) fn receive_batch(&mut self, mut messages: Vec<String>) {
        if let Some(message) = messages.pop() {
            self.present(message);
        }
    }

    pub(super) fn capability_changed(&mut self, enabled: bool) -> bool {
        std::mem::replace(&mut self.capability_enabled, enabled) != enabled
    }

    pub(super) fn set_recent_limit(&mut self, limit: Option<usize>) -> bool {
        if self.recent_limit == limit {
            return false;
        }
        self.recent_limit = limit;
        if limit.is_none() {
            self.recent = None;
        }
        true
    }

    pub(super) fn completion_read(&self) -> Option<CompletionRead> {
        if self.capability_enabled {
            Some(CompletionRead::Drain)
        } else {
            self.recent_limit.map(CompletionRead::Recent)
        }
    }

    /// Return whether the existing wake loop must retry a contended read.
    pub(super) fn settle_completion(
        &mut self,
        session: &Arc<TimerSession>,
        read: CompletionRead,
        messages: Option<Vec<String>>,
    ) -> bool {
        let Some(messages) = messages else {
            return true;
        };
        match read {
            CompletionRead::Drain => {
                self.recent = None;
                self.receive_batch(messages);
            }
            CompletionRead::Recent(_) => {
                self.recent = Some(RecentProjection {
                    session: Arc::downgrade(session),
                    messages: Arc::from(messages),
                });
            }
        }
        false
    }

    pub(super) fn recent_messages(&self, session: &Arc<TimerSession>) -> Option<Arc<[String]>> {
        self.recent.as_ref()
            .filter(|recent| recent.session.as_ptr() == Arc::as_ptr(session))
            .map(|recent| recent.messages.clone())
    }

    fn present(&mut self, message: String) {
        if self.current.is_none() {
            self.focus_origin = None;
        }
        self.revision = self.revision.wrapping_add(1).max(1);
        self.current = Some(Alert {
            revision: self.revision,
            message,
            scroll: ScrollHandle::default(),
        });
    }

    pub(super) fn current(&self) -> Option<(u64, &str, ScrollHandle)> {
        self.current
            .as_ref()
            .map(|alert| (alert.revision, alert.message.as_str(), alert.scroll.clone()))
    }

    pub(super) fn mount(&self) -> Option<floating_workspace::MountIdentity> {
        self.current
            .as_ref()
            .map(|alert| floating_workspace::MountIdentity {
                generation: alert.revision,
                session_epoch: SESSION_EPOCH,
            })
    }

    pub(super) fn is_current_mount(&self, mount: floating_workspace::MountIdentity) -> bool {
        mount.session_epoch == SESSION_EPOCH
            && self
                .current
                .as_ref()
                .is_some_and(|alert| alert.revision == mount.generation)
    }

    pub(super) fn focus_handle(&mut self, cx: &mut Context<RootWindow>) -> FocusHandle {
        self.focus.get_or_insert_with(|| cx.focus_handle()).clone()
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus
            .as_ref()
            .is_some_and(|focus| focus.is_focused(window) || focus.contains_focused(window, cx))
    }

    fn update_focus_origin(&mut self, origin: Option<FocusOrigin>) {
        if self.current.is_some()
            && let Some(origin) = origin
        {
            self.focus_origin = Some(origin);
        }
    }

    pub(super) fn dismiss(&mut self, revision: u64) -> bool {
        if self
            .current
            .as_ref()
            .is_none_or(|alert| alert.revision != revision)
        {
            return false;
        }
        self.current = None;
        true
    }

    fn take_focus_origin(&mut self) -> Option<FocusOrigin> {
        self.focus_origin.take()
    }
}

fn capture_focus_origin(root: &RootWindow, window: &Window, cx: &App) -> Option<FocusOrigin> {
    if !root.floating_workspace_host_is_current()
        || root
            .root_window
            .is_none_or(|host| host.window_id() != window.window_handle().window_id())
    {
        return None;
    }
    let focus = window
        .focused(cx)
        .filter(|focus| root.external_owner_is_current(Some(focus), window, cx))?;
    let query_focus = root.query.read(cx).focus_handle(cx);
    let search = query_focus.contains(&focus, window);
    let owner = root.floating_workspace.focused_window().and_then(|key| {
        let mount = root.floating_workspace.mounted_identity(key)?;
        (key != KEY && root.floating_workspace_mount_is_current(key, mount, cx))
            .then_some((key, mount))
    });
    Some(FocusOrigin {
        focus: Some(focus),
        owner,
        search,
        window: window.window_handle().window_id(),
        native: root.native_window,
        visibility_revision: root
            .root_visibility
            .request_revision
            .load(Ordering::Acquire),
    })
}

fn restore_focus_after_dismiss(
    root: &mut RootWindow,
    origin: Option<FocusOrigin>,
    window: &mut Window,
    cx: &mut Context<RootWindow>,
) {
    if !root.floating_workspace_host_is_current()
        || root
            .root_window
            .is_none_or(|host| host.window_id() != window.window_handle().window_id())
    {
        return;
    }

    let revision = root
        .root_visibility
        .request_revision
        .load(Ordering::Acquire);
    let native_identity = root.native_window.map(|native| native.identity);
    let saved_focus = origin.and_then(|origin| {
        let exact_host = origin.window == window.window_handle().window_id()
            && origin.visibility_revision == revision
            && origin.native.map(|native| native.identity) == native_identity;
        let exact_owner = origin
            .owner
            .is_none_or(|(key, mount)| root.floating_workspace_mount_is_current(key, mount, cx));
        let focus = origin.focus?;
        let exact_target = if origin.search {
            root.query.focus_handle(cx).contains(&focus, window)
        } else {
            root.focus_handle.contains(&focus, window)
        };
        (exact_host && exact_owner && exact_target).then_some(focus)
    });

    if let Some(focus) = saved_focus {
        focus.focus(window, cx);
    } else if root.floating_workspace.focused_window().is_some() {
        root.focus_focused_floating_window(window, cx);
    } else {
        root.query.focus_handle(cx).focus(window, cx);
    }
}

impl RootWindow {
    pub(super) fn timer_completion_dialog_enabled(&self) -> bool {
        multi_launcher::settings::provider_capability_enabled(
            self.enabled_capabilities.as_ref(), "timer", "completion_dialog",
        )
    }
}

pub(super) fn sync_floating_mount(
    root: &mut RootWindow,
    window: &Window,
    cx: &mut Context<RootWindow>,
) {
    let enabled = root.timer_completion_dialog_enabled();
    if root.timer_finished.capability_changed(enabled) {
        root.timer_wake.notify();
    }
    if !root.timer_finished.owns_focus(window, cx) {
        let focus_origin = capture_focus_origin(root, window, cx);
        root.timer_finished.update_focus_origin(focus_origin);
    }
    let Some(mount) = root.timer_finished.mount() else {
        root.floating_workspace.unmount(KEY);
        return;
    };
    if !root.floating_workspace.is_mounted(KEY, mount) {
        root.floating_workspace.mount_preserving_focus(KEY, mount);
        root.floating_workspace.raise_preserving_focus(KEY);
    }
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    window: &Window,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let (revision, message, scroll) = root.timer_finished.current()?;
    let message = message.to_owned();
    let mount = root.timer_finished.mount()?;
    if !root.floating_workspace_mount_is_current(KEY, mount, cx) {
        return None;
    }

    let fitted = root.floating_workspace.fit_client_window(KEY, DEFAULT_SIZE, None)?;
    let workspace_origin = root.root_scroll.bounds().origin;
    let title_capture = root.floating_workspace.reserve_capture(
        KEY,
        mount,
        floating_workspace::PointerKind::Move,
    )?;
    let focus = root.timer_finished.focus_handle(cx);
    let focused = root.timer_finished.owns_focus(window, cx);
    Some(render_frame(
        revision,
        mount,
        fitted,
        workspace_origin,
        title_capture,
        message,
        scroll,
        focus,
        focused,
        metrics,
        palette,
        cx,
    ))
}

fn render_frame(
    revision: u64,
    mount: floating_workspace::MountIdentity,
    fitted: floating_workspace::FittedFloatingRect,
    workspace_origin: Point<Pixels>,
    capture: floating_workspace::PointerCapturePayload,
    message: String,
    message_scroll: ScrollHandle,
    focus: FocusHandle,
    focused: bool,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
    cx: &mut Context<RootWindow>,
) -> AnyElement {
    let key = KEY;
    let title_geometry = fitted;
    let payload = FloatingWorkspacePointerPayload {
        capture,
        resize: None,
        geometry: title_geometry,
    };
    let mouse_payload = payload.clone();
    let drag_payload = payload;
    let title_bar = div()
        .id(("timer-finished-title", mount.generation))
        .role(Role::Group)
        .flex()
        .flex_shrink_0()
        .items_center()
        .w_full()
        .h(px(TITLE_HEIGHT))
        .px(px(4.0))
        .bg(appearance::to_hsla(palette.control_active_fill))
        .text_color(appearance::to_hsla(palette.primary_text))
        .child(
            div()
                .id(("timer-finished-drag", mount.generation))
                .role(Role::Group)
                .aria_label("Timer Finished title bar drag region")
                .flex()
                .flex_1()
                .h_full()
                .items_center()
                .justify_center()
                .pl(px(28.0))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                        root.begin_floating_workspace_pointer_capture(
                            &mouse_payload,
                            event.position,
                            window,
                            cx,
                        );
                        cx.stop_propagation();
                    }),
                )
                .on_drag(drag_payload, |_, _, _, cx| cx.new(|_| Empty))
                .child(Label::new("Timer Finished").text_size(px(metrics.heading_text_size))),
        )
        .child(
            Button::new("timer-finished-close")
                .child(Label::new("×").id("timer-finished-close-glyph").text_size(px(20.0)))
                .accessibility_label("Close Timer Finished")
                .small().ghost().w(px(28.0)).h(px(28.0)).px_0()
                .on_click(cx.listener(move |root, _, window, cx| {
                    dismiss(root, revision, mount, window, cx);
                })),
        );
    let body = div()
        .id(("timer-finished-content", mount.generation))
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .justify_between()
        .gap(px(2.0))
        .px(px(BODY_INSET))
        .py(px(BODY_INSET))
        .child(
            div()
                .id(("timer-finished-message", mount.generation))
                .flex()
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .overflow_y_scroll()
                .track_scroll(&message_scroll)
                .on_scroll(|_, _, cx| cx.stop_propagation())
                .child(Label::new(message).text_sm().w_full()),
        )
        .child(
            div().flex_shrink_0().w_full().flex().child(
                Button::new("timer-finished-ok")
                    .label("OK").small().h(px(28.0))
                    .on_click(cx.listener(move |root, _, window, cx| {
                        dismiss(root, revision, mount, window, cx);
                    })),
            ),
        );
    floating_workspace::floating_frame(
        SharedString::from("timer-finished-frame"),
        SharedString::from("Timer Finished"),
        fitted.relative_to(workspace_origin),
        appearance::to_hsla(palette.window_surface),
        appearance::to_hsla(if focused {
            palette.focus
        } else {
            palette.control_border
        }),
        metrics.corner_radius,
        title_bar,
        body,
    )
    .track_focus(&focus)
    .key_context("TimerFinishedWindow")
    .capture_action(
        cx.listener(move |root, _: &gpui_kit::base::input::Escape, window, cx| {
            if !root.timer_finished.owns_focus(window, cx)
                || window.has_active_dialog(cx)
                || !quick_help_escape_capture_should_close(&window.context_stack(), true)
                || !root.floating_workspace_mount_is_current(key, mount, cx)
            {
                return;
            }
            if !root.pane_escape_latched {
                root.pane_escape_latched = true;
                dismiss(root, revision, mount, window, cx);
            }
            cx.stop_propagation();
        }),
    )
    .capture_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
        if event.keystroke.key != "escape"
            || event.keystroke.modifiers != Modifiers::default()
            || !root.timer_finished.owns_focus(window, cx)
            || window.has_active_dialog(cx)
            || !quick_help_escape_capture_should_close(&window.context_stack(), true)
            || !root.floating_workspace_mount_is_current(key, mount, cx)
        {
            return;
        }
        window.prevent_default();
        cx.stop_propagation();
        if !root.pane_escape_latched && !event.is_held {
            root.pane_escape_latched = true;
            dismiss(root, revision, mount, window, cx);
        }
    }))
    .capture_any_mouse_down(cx.listener(|root, _, window, cx| {
        if !root.timer_finished.owns_focus(window, cx) {
            let focus_origin = capture_focus_origin(root, window, cx);
            root.timer_finished.update_focus_origin(focus_origin);
        }
        root.capture_root_pointer_down(cx);
    }))
    .on_mouse_down(
        MouseButton::Left,
        cx.listener(move |root, _, window, cx| {
            root.raise_timer_finished_visually(key, mount, window, cx);
        }),
    )
    .on_drag_move(cx.listener(
        move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
            let payload = event.drag(cx).clone();
            root.update_floating_workspace_pointer_drag(key, &payload, event.event.position, cx);
        },
    ))
    .into_any_element()
}

impl RootWindow {
    pub(super) fn raise_timer_finished_visually(
        &mut self,
        key: floating_workspace::FloatingWindowKey,
        mount: floating_workspace::MountIdentity,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if key == KEY
            && self.floating_workspace_mount_is_current(key, mount, cx)
            && self.floating_workspace_host_is_current()
            && self
                .root_window
                .is_some_and(|host| host.window_id() == window.window_handle().window_id())
            && self.floating_workspace.raise_preserving_focus(key)
        {
            cx.notify();
        }
    }
}

fn dismiss(
    root: &mut RootWindow,
    revision: u64,
    mount: floating_workspace::MountIdentity,
    window: &mut Window,
    cx: &mut Context<RootWindow>,
) {
    if !root.timer_finished.is_current_mount(mount)
        || root
            .timer_finished
            .current()
            .is_none_or(|(current, _, _)| current != revision)
        || !root.floating_workspace_mount_is_current(KEY, mount, cx)
        || !root.floating_workspace_host_is_current()
        || root
            .root_window
            .is_none_or(|host| host.window_id() != window.window_handle().window_id())
        || window.has_active_dialog(cx)
        || context_stack_has_primary(&window.context_stack(), "PopupMenu")
    {
        return;
    }
    let owned_focus = root.timer_finished.owns_focus(window, cx);
    if root.timer_finished.dismiss(revision) {
        let focus_origin = root.timer_finished.take_focus_origin();
        root.floating_workspace.unmount(KEY);
        if owned_focus {
            restore_focus_after_dismiss(root, focus_origin, window, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{CompletionRead, State, TimerSession};
    use multi_launcher::platform::app_data::AppDataRoot;
    use std::sync::Arc;

    #[test]
    fn timer_finished_coalesces_batch_and_rejects_stale_dismiss() {
        let mut state = State::default();
        state.receive_batch(vec!["one".into(), "latest in batch".into()]);
        let (first_revision, first_message, _) = state.current().unwrap();
        assert_eq!(first_message, "latest in batch");

        state.receive_batch(vec!["replacement".into()]);
        let (replacement_revision, replacement_message, _) = state.current().unwrap();
        assert!(replacement_revision > first_revision);
        assert_eq!(replacement_message, "replacement");
        assert!(!state.dismiss(first_revision));
        assert_eq!(state.current().unwrap().1, "replacement");
        assert!(state.dismiss(replacement_revision));
        assert!(state.current().is_none());
    }

    #[test]
    fn timer_recent_projection_retries_without_losing_rows_and_clears_on_drain() {
        let directory = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let session = Arc::new(TimerSession::start(root.clone(), Arc::new(|| {})).unwrap());
        let mut state = State::default();
        assert_eq!(state.completion_read(), None);
        assert!(state.set_recent_limit(Some(2)));
        assert!(!state.set_recent_limit(Some(2)));
        let recent = CompletionRead::Recent(2);
        assert_eq!(state.completion_read(), Some(recent));
        assert!(!state.settle_completion(&session, recent, Some(vec!["recent".into()])));
        assert!(state.settle_completion(&session, recent, None));
        assert_eq!(state.recent_messages(&session).unwrap()[0], "recent");
        assert!(!state.settle_completion(&session, recent, Some(Vec::new())));
        assert!(state.recent_messages(&session).unwrap().is_empty());

        assert!(!state.settle_completion(&session, recent, Some(vec!["pending".into()])));
        assert!(state.capability_changed(true));
        assert_eq!(state.completion_read(), Some(CompletionRead::Drain));
        assert!(state.settle_completion(&session, CompletionRead::Drain, None));
        assert!(state.current().is_none());
        assert!(!state.settle_completion(&session, CompletionRead::Drain, Some(vec!["older".into(), "pending".into()])));
        assert!(state.recent_messages(&session).is_none());
        let (revision, message, _) = state.current().unwrap();
        assert_eq!(message, "pending");
        assert!(state.dismiss(revision));
        assert!(!state.settle_completion(&session, CompletionRead::Drain, Some(Vec::new())));
        assert!(state.current().is_none());

        assert!(state.capability_changed(false));
        assert!(!state.settle_completion(&session, recent, Some(vec!["old session".into()])));
        session.shutdown().unwrap();
        let next = Arc::new(TimerSession::start(root, Arc::new(|| {})).unwrap());
        assert!(state.recent_messages(&next).is_none());
        assert!(state.set_recent_limit(None));
        assert!(state.recent.is_none());
        assert_eq!(state.completion_read(), None);
        next.shutdown().unwrap();
    }

    #[test]
    fn timer_finished_capability_reenable_requests_a_drain_without_replacing_current_alert() {
        let mut state = State::default();
        assert!(state.capability_changed(true));
        assert!(!state.capability_changed(true));
        state.receive_batch(vec!["currently displayed".into()]);
        let (displayed_revision, _, _) = state.current().unwrap();

        assert!(state.capability_changed(false));
        let (current_revision, current_message, _) = state.current().unwrap();
        assert_eq!(current_revision, displayed_revision);
        assert_eq!(current_message, "currently displayed");
        assert!(state.dismiss(displayed_revision));
        assert!(state.current().is_none());

        assert!(!state.capability_changed(false));
        assert!(state.current().is_none());
        assert!(state.capability_changed(true));
        assert!(!state.capability_changed(true));
        assert!(state.current().is_none());
        state.receive_batch(vec!["pending old".into(), "pending latest".into()]);
        let (reenabled_revision, message, _) = state.current().unwrap();
        assert!(reenabled_revision > displayed_revision);
        assert_eq!(message, "pending latest");
    }
}
