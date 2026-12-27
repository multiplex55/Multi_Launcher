//! Independent controls for the single checked Window/GIF recording.
//! The UI task owns the same run while the root is hidden and during forced quit.
use super::*;
use gpui_kit::component::notification::{Notification, NotificationDelivery};
use multi_launcher::recording::{
    RecorderState, RecordingControllerOutcome, RecordingControllerSnapshot, RecordingDurationLimit,
    RecordingRequest, RecordingWriterPreparation,
};
use screen_recorder_run::{Control, Finished, RunOwner, repoll_after};

pub(super) const WAIT: &str =
    "Finish or discard the active recording before capturing another screen.";

#[derive(Default)]
pub(super) struct Host {
    owner: Rc<RefCell<RunOwner>>,
    driver: Option<gpui::Task<()>>,
    driving: Option<u64>,
    compact: Option<Compact>,
    publication: Option<(u64, u64)>,
    exit_requested: bool,
    last_result: Option<String>,
}

impl Host {
    pub(super) fn attach_stop_hotkey_bridge(&self, bridge: &multi_launcher::recording::RecordingStopHotkeyBridge) {
        self.owner.borrow().attach_stop_hotkey_bridge(bridge);
    }

    pub(super) fn stop_hotkey_generation(&self, generation: u64) -> Result<bool, String> {
        self.owner.borrow().control(generation, Control::Stop)
    }

    pub(super) fn can_start(&self) -> bool {
        !self.exit_requested && self.owner.borrow().can_start()
    }

    pub(super) fn active(&self) -> bool {
        !self.owner.borrow().shutdown_ready()
    }

    pub(super) fn admit_capture(&self) -> Result<(), String> {
        if self.owner.borrow().conflicts_with_capture() {
            Err(WAIT.into())
        } else {
            Ok(())
        }
    }

    pub(super) fn observe_search_publication(&mut self, publication: u64) {
        self.publication = self
            .owner
            .borrow()
            .generation()
            .map(|generation| (publication, generation));
    }

    pub(super) fn stop_from_search(&self, publication: u64) -> Result<(), String> {
        let owner = self.owner.borrow();
        let Some(generation) = owner.generation() else {
            return Err("No screen recording is active.".into());
        };
        if self.publication != Some((publication, generation)) {
            return Err("The recording changed. Search for record again.".into());
        }
        if !owner.control(generation, Control::Stop)? {
            return Err("Stop is available while recording.".into());
        }
        Ok(())
    }

    // The app quit observer runs after our native windows may have gone.
    // Await the existing driver instead of installing another signal waiter.
    pub(super) fn shutdown(&mut self) -> Option<gpui::Task<()>> {
        self.compact = None;
        self.owner.borrow_mut().request_shutdown();
        self.driver.take()
    }

    pub(super) fn setup_status(&self) -> (bool, Option<String>) {
        (self.active(), self.last_result.clone())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Mount {
    generation: u64,
    id: WindowId,
    native: NativeWindow,
}

struct Compact {
    mount: Mount,
    window: AnyWindowHandle,
    view: Entity<RecordingView>,
    closed: Subscription,
}

#[derive(Clone, PartialEq, Eq)]
struct Model {
    status: String,
    stop: bool,
    discard: bool,
    countdown: bool,
}

impl Model {
    fn from_snapshot(snapshot: &RecordingControllerSnapshot) -> Self {
        let status = match snapshot.session.state() {
            RecorderState::Idle => "Waiting".to_owned(),
            RecorderState::Selecting => match &snapshot.preparation {
                Some(RecordingWriterPreparation::Ready) => "Preparing capture…".to_owned(),
                Some(RecordingWriterPreparation::Failed(error)) => {
                    format!("Could not prepare: {error}")
                }
                _ => "Preparing encoder…".to_owned(),
            },
            RecorderState::Countdown { remaining } => {
                format!("Starting in {:.0}…", remaining.as_secs_f64().ceil())
            }
            RecorderState::Recording { elapsed, .. } => {
                let seconds = elapsed.as_secs();
                match snapshot
                    .session
                    .request()
                    .map(|r| r.options().duration_limit())
                {
                    Some(RecordingDurationLimit::Timed(limit)) => {
                        format!("Recording · {seconds}s / {}s", limit.as_secs())
                    }
                    Some(RecordingDurationLimit::Unlimited) => {
                        format!("Recording · Unlimited · {seconds}s")
                    }
                    None => format!("Recording · {seconds}s"),
                }
            }
            RecorderState::Finalizing { .. } | RecorderState::Completed(_) => {
                "Finalizing output…".to_owned()
            }
            RecorderState::Failed(error) => format!("Failed: {error}"),
            RecorderState::Cancelled => "Discarding…".to_owned(),
        };
        Self {
            status,
            stop: Control::Stop.enabled(snapshot),
            discard: Control::Discard.enabled(snapshot),
            countdown: Control::CountdownEscape.enabled(snapshot),
        }
    }
}

struct RecordingView {
    root: WeakEntity<RootWindow>,
    mount: Option<Mount>,
    focus: FocusHandle,
    model: Model,
}

impl RecordingView {
    fn deliver(&self, action: Control, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mount) = self.mount else { return };
        if window.window_handle().window_id() != mount.id
            || checked_native_window(window).ok().flatten() != Some(mount.native)
            || current_foreground_identity() != Some(mount.native.identity)
            || !window.is_window_active()
            || window.has_active_prompt()
            || window.has_active_dialog(cx)
            || !self.focus.contains_focused(window, cx)
        {
            return;
        }
        let id = cx.entity_id();
        let _ = self.root.update(cx, |root, cx| {
            if root.restart_admission.is_fenced()
                || !root
                    .recording
                    .compact
                    .as_ref()
                    .is_some_and(|host| host.mount == mount && host.view.entity_id() == id)
            {
                return;
            }
            let result = root
                .recording
                .owner
                .borrow()
                .control(mount.generation, action);
            if let Err(error) = result {
                window.push_notification(
                    Notification::error(error).delivery(NotificationDelivery::InApp),
                    cx,
                );
            }
        });
    }
}

impl Render for RecordingView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("screen-recorder-controller")
            .size_full()
            .p_3()
            .flex()
            .flex_col()
            .gap_3()
            .track_focus(&self.focus)
            .key_context("ScreenRecordingController")
            .on_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                    && view.model.countdown
                {
                    view.deliver(Control::CountdownEscape, window, cx);
                    cx.stop_propagation();
                }
            }))
            .child(Label::new(self.model.status.clone()).id("screen-recorder-status"))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("screen-recorder-stop")
                            .label("Stop")
                            .disabled(!self.model.stop)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.deliver(Control::Stop, window, cx)
                            })),
                    )
                    .child(
                        Button::new("screen-recorder-discard")
                            .label("Discard")
                            .disabled(!self.model.discard)
                            .on_click(cx.listener(|view, _, window, cx| {
                                view.deliver(Control::Discard, window, cx)
                            })),
                    ),
            )
    }
}

impl Compact {
    fn open(
        root: WeakEntity<RootWindow>,
        generation: u64,
        model: Model,
        app: &mut App,
    ) -> Result<Self, String> {
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(size(px(300.), px(128.)), app)),
            titlebar: Some(TitlebarOptions {
                title: Some("Recording".into()),
                ..Default::default()
            }),
            is_resizable: false,
            is_minimizable: false,
            show: true,
            focus: true,
            ..Default::default()
        };
        let source = root.clone();
        let (window, view) = crate::gpui_frontend::open_ordinary_window(options, app, move |window, app| {
            // The title bar never means Stop or Discard. Retirement explicitly removes this window.
            window.on_window_should_close(app, |_, _| false);
            app.new(|cx| RecordingView {
                root: source,
                focus: cx.focus_handle(),
                mount: None,
                model,
            })
        })
        .map_err(|e| format!("Could not open Recording: {e}"))?;
        let admitted = window
            .update(app, |_, window, app| -> Result<Self, String> {
                let native =
                    checked_native_window(window)?.ok_or("Missing Recording window identity.")?;
                let handle = window.window_handle();
                let mount = Mount {
                    generation,
                    id: handle.window_id(),
                    native,
                };
                view.update(app, |view, cx| {
                    view.mount = Some(mount);
                    view.focus.focus(window, cx);
                    cx.notify();
                });
                let closed = app.on_window_closed(move |app, id| {
                    if id == mount.id {
                        let _ = root.update(app, |root, _| {
                            if root
                                .recording
                                .compact
                                .as_ref()
                                .is_some_and(|host| host.mount == mount)
                            {
                                root.recording.compact = None;
                                let _ = root
                                    .recording
                                    .owner
                                    .borrow()
                                    .control(generation, Control::Discard);
                            }
                        });
                    }
                });
                Ok(Self {
                    mount,
                    window: handle,
                    view: view.clone(),
                    closed,
                })
            })
            .map_err(|err| err.to_string())
            .and_then(|result| result);
        if admitted.is_err() {
            let _ = window.update(app, |_, window, _| window.remove_window());
        }
        admitted
    }

    fn retire(self, cx: &mut Context<RootWindow>) {
        drop(self.closed);
        let _ = self.window.update(cx, |_, window, _| {
            if window.window_handle().window_id() == self.mount.id
                && checked_native_window(window).ok().flatten() == Some(self.mount.native)
            {
                window.remove_window();
            }
        });
    }
}

impl RootWindow {
    pub(super) fn start_recording(
        &mut self,
        request: RecordingRequest,
        path: PathBuf,
        permit: EffectPermit,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.coordinate_commands.is_busy() { return Err(super::coordinate_commands::WAIT.into()); }
        let owner = self.recording.owner.clone();
        let prepared = owner
            .borrow_mut()
            .prepare(request, path, &self.activity_center, permit);
        let Some(generation) = owner.borrow().generation() else {
            return Err(prepared
                .err()
                .unwrap_or_else(|| "The recording did not start.".into()));
        };
        self.recording.driving = Some(generation);
        self.recording.last_result = None;
        let mut error = prepared.err();
        if error.is_none() {
            let model = Model::from_snapshot(&owner.borrow().snapshot());
            match Compact::open(cx.weak_entity(), generation, model, cx) {
                Ok(compact) => self.recording.compact = Some(compact),
                Err(reason) => error = Some(reason),
            }
        }
        if error.is_some() {
            // A writer can already be installed even when handoff fails. Cancel
            // before the first poll and still drive it to actual retirement.
            let _ = owner.borrow().control(generation, Control::Discard);
        }
        let wake = owner.borrow().wake();
        self.recording.driver = Some(cx.spawn(async move |root, cx| {
            loop {
                let finished = owner.borrow_mut().poll();
                if let Some(finished) = finished {
                    let _ = root.update(cx, |root, cx| root.recording_finished(finished, cx));
                    break;
                }
                let snapshot = owner.borrow().snapshot();
                let deadline =
                    repoll_after(&snapshot).map(|delay| cx.background_executor().timer(delay));
                let model = Model::from_snapshot(&snapshot);
                let _ = root.update(cx, |root, cx| {
                    if let Some(host) = root
                        .recording
                        .compact
                        .as_ref()
                        .filter(|host| host.mount.generation == generation)
                        && host.view.read(cx).model != model
                    {
                        host.view.update(cx, |view, cx| {
                            view.model = model;
                            cx.notify();
                        });
                    }
                });
                if !screen_draw_capture::wait(&wake, deadline).await {
                    break;
                }
            }
        }));
        // A Stop row published before admission must never own the new run.
        if self.launcher_results.actions.iter().any(|row| matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "recording")) {
            let query = self.query.read(cx).value().to_string();
            self.refresh_launcher_results(query, cx);
        }
        error.map_or(Ok(()), Err)
    }

    fn recording_finished(&mut self, finished: Finished, cx: &mut Context<Self>) {
        if self.recording.driving != Some(finished.generation) {
            return;
        }
        self.recording.driving = None;
        if let Some(host) = self
            .recording
            .compact
            .take_if(|host| host.mount.generation == finished.generation)
        {
            host.retire(cx);
        }
        self.recording.publication = None;
        let message = match &finished.outcome {
            RecordingControllerOutcome::Saved(path) => format!("Saved {}", path.display()),
            RecordingControllerOutcome::Discarded => "Output discarded".to_owned(),
            RecordingControllerOutcome::Failed(error) => format!("Output failed: {error}"),
        };
        self.recording.last_result = Some(message.clone());
        if let Some(setup) = &self.screen_recorder.view {
            setup.update(cx, |setup, cx| {
                setup.set_run_status(false, Some(message.clone()), cx)
            });
        }
        if std::mem::take(&mut self.recording.exit_requested) {
            // If another owner subsequently vetoes exit, a fresh controller
            // must remain available; old controls lost their mount above.
            self.recording.owner = Rc::default();
            self.request_quit(cx);
            return;
        }
        if let Some(window) = self.root_window {
            let _ = window.update(cx, |_, window, app| {
                let notification = match finished.outcome {
                    RecordingControllerOutcome::Saved(_) => Notification::success(message),
                    RecordingControllerOutcome::Discarded => Notification::info(message),
                    RecordingControllerOutcome::Failed(_) => Notification::error(message),
                };
                window.push_notification(notification.delivery(NotificationDelivery::InApp), app);
            });
        }
        cx.notify();
    }

    pub(super) fn defer_recording_quit(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.recording.active() {
            return false;
        }
        self.recording.exit_requested = true;
        self.recording.owner.borrow_mut().request_shutdown();
        self.restart_status = Some("Waiting for recording to finish closing…".into());
        cx.notify();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Control, Host, Model, RecordingControllerOutcome, RecordingRequest, RunOwner};
    use crate::gpui_restart::RestartAdmission;
    use multi_launcher::{
        activity::ActivityCenter,
        mkmacro::ScreenRect,
        recording::{
            CaptureSource, CaptureTarget, RecordingBackend, RecordingFormat, RecordingOptions,
        },
    };
    use std::{
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
        time::{Duration, Instant},
    };

    #[derive(Default)]
    struct NoCapture(AtomicBool);
    impl RecordingBackend for NoCapture {
        fn create_source(
            &self,
            _: &RecordingRequest,
            _: u64,
        ) -> Result<Box<dyn CaptureSource>, String> {
            self.0.store(true, Ordering::Release);
            Err("This test never acquires a native target".into())
        }
    }

    #[test]
    fn hidden_recorder_retains_capture_guard_and_quit_permit_through_writer_retirement() {
        let backend = Arc::new(NoCapture::default());
        let admission = Arc::new(RestartAdmission::default());
        let mut host = Host::default();
        *host.owner.borrow_mut() = RunOwner::with_backend(backend.clone());
        let bounds = ScreenRect::new(0, 0, 32, 24);
        let request = RecordingRequest::new(
            CaptureTarget::window(100, 200, 300, bounds).unwrap(),
            bounds,
            RecordingOptions::defaults_for(RecordingFormat::Gif),
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        host.observe_search_publication(41);
        let generation = host
            .owner
            .borrow_mut()
            .prepare(
                request,
                dir.path().join("test.gif"),
                &ActivityCenter::new(),
                admission.admit().unwrap(),
            )
            .unwrap();
        assert!(host.active());
        assert!(host.admit_capture().is_err());
        assert!(host.stop_from_search(41).unwrap_err().contains("changed"));
        host.observe_search_publication(42);
        assert!(
            host.stop_from_search(42)
                .unwrap_err()
                .contains("while recording")
        );
        assert!(
            !host
                .owner
                .borrow()
                .control(generation + 1, Control::Discard)
                .unwrap()
        );
        let model = Model::from_snapshot(&host.owner.borrow().snapshot());
        assert!(!model.stop && model.discard && !model.countdown);
        // No presenter or foreground window participates in either shutdown
        // or retirement, even when setup has already gone away.
        assert!(host.shutdown().is_none());
        assert!(host.active());
        assert_eq!(admission.pending_effects(), 1);
        let deadline = Instant::now() + Duration::from_secs(10);
        let finished = loop {
            if let Some(finished) = host.owner.borrow_mut().poll() {
                break finished;
            }
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(finished.generation, generation);
        assert_eq!(finished.outcome, RecordingControllerOutcome::Discarded);
        assert!(!host.active());
        assert!(host.admit_capture().is_ok());
        assert!(!host.can_start());
        assert_eq!(admission.pending_effects(), 0);
        assert!(!backend.0.load(Ordering::Acquire));
        assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    }
}
