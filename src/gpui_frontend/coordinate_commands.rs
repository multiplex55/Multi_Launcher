//! Coordinate commands share the Mouse Settings controller and the native
//! one-shot capture owner. Publication follows native teardown and restoration.

use super::*;
use multi_launcher::commands::CoordinateToolCommand as Command;
use multi_launcher::coordinate_tool::{
    CaptureOutcome, CaptureSessionId, CoordinateCaptureController, CoordinateSpace,
    CoordinateSample, FormattedCoordinate, NativeCoordinateCaptureRuntime, format_coordinate,
};
use multi_launcher::launcher_parking::LauncherParkingTransaction;
use std::time::Duration;

pub(super) const WAIT: &str = "Wait for coordinate picking to finish or cancel it.";

#[derive(Default)]
pub(super) struct Host {
    capture: Option<Pick>,
    publishing: Option<Authority>,
}

struct Pick {
    id: Option<CaptureSessionId>,
    space: CoordinateSpace,
    root: NativeWindow,
    revision: u64,
    visible: bool,
    search_epoch: u64,
    query: String,
    parking: Option<LauncherParkingTransaction<u64>>,
    parked_foreground: Option<ForegroundIdentity>,
    publish: bool,
    outcome: Option<CaptureOutcome>,
    restore_error: Option<String>,
    controller: CoordinateCaptureController,
    authority: Authority,
    permit: EffectPermit,
}

#[derive(Clone)]
struct Authority {
    native: NativeWindow,
    visibility: RootVisibility,
    revision: u64,
    visible: bool,
    foreground: Option<ForegroundIdentity>,
    generation: Arc<AtomicU64>,
    generation_value: u64,
    epoch: Arc<AtomicU64>,
    epoch_value: u64,
    admission: Arc<RestartAdmission>,
    allowed: Arc<AtomicBool>,
    gate: Arc<external_launch::EffectGate>,
}

impl Authority {
    fn capture(root: &RootWindow) -> Result<Self, String> {
        let native = root.native_window.ok_or("The launcher window is unavailable.")?;
        let visible = root.root_visibility.visible.load(Ordering::Acquire);
        let foreground = current_foreground_identity();
        if !native_window_is_valid(native) || (visible && foreground != Some(native.identity)) {
            return Err("Activate the launcher before running a coordinate command.".into());
        }
        Ok(Self {
            native, visible, foreground,
            visibility: root.root_visibility.clone(),
            revision: root.root_visibility.request_revision.load(Ordering::Acquire),
            generation: root.launcher_results.generation_signal.clone(),
            generation_value: root.launcher_results.generation,
            epoch: root.search_command_epoch_signal.clone(),
            epoch_value: root.search_command_epoch,
            admission: root.restart_admission.clone(),
            allowed: Arc::new(AtomicBool::new(true)),
            gate: Arc::new(external_launch::EffectGate::default()),
        })
    }

    fn current(&self) -> bool {
        !self.admission.is_fenced() && self.current_under_admission()
    }

    // claim_if_unfenced holds the restart mutex while checking and claiming
    // the gate. Re-entering is_fenced here would deadlock every command.
    fn current_under_admission(&self) -> bool {
        self.allowed.load(Ordering::Acquire)
            && self.visibility.is_current(self.revision, self.visible)
            && self.visibility.active.load(Ordering::Acquire)
            && !self.visibility.retired.load(Ordering::Acquire)
            && self.generation.load(Ordering::Acquire) == self.generation_value
            && self.epoch.load(Ordering::Acquire) == self.epoch_value
            && native_window_is_valid(self.native)
            && current_foreground_identity() == self.foreground
    }

    fn claim(&self) -> bool {
        self.admission.claim_if_unfenced(|| claim_current(&self.gate, || self.current_under_admission()))
            .unwrap_or(false)
    }

    fn revoke(&self) {
        self.allowed.store(false, Ordering::Release);
        self.gate.revoke_pending();
    }
}

fn claim_current(gate: &external_launch::EffectGate, current: impl FnOnce() -> bool) -> bool {
    gate.claim(current)
}

impl Host {
    pub(super) fn is_busy(&self) -> bool {
        self.capture.is_some() || self.publishing.is_some()
    }

    pub(super) fn cancel(&mut self) {
        if let Some(pick) = &mut self.capture {
            pick.publish = false;
            pick.authority.revoke();
            pick.controller.cancel();
        }
        if let Some(authority) = &self.publishing { authority.revoke(); }
    }
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    search_providers::search_routed(
        [&multi_launcher::plugins::mouse::MousePlugin as &dyn multi_launcher::plugin::Plugin],
        query, enabled, capabilities,
    ).iter().any(|(provider, row)| provider == "mouse" && row == action)
}

trait Clipboard {
    fn write(&mut self, text: &str) -> Result<(), String>;
}

struct SystemClipboard<'a>(&'a dyn Fn() -> bool);

impl Clipboard for SystemClipboard<'_> {
    fn write(&mut self, text: &str) -> Result<(), String> {
        external_launch::copy_if_current(
            &multi_launcher::clipboard_modify::clipboard::ArboardClipboardBackend, text, self.0,
        )
    }
}

fn publish(
    sample: &CoordinateSample,
    space: CoordinateSpace,
    current: bool,
    clipboard: &mut dyn Clipboard,
    record: impl FnOnce(FormattedCoordinate),
) -> Result<Option<String>, String> {
    if !current {
        return Ok(None);
    }
    let formatted = format_coordinate(sample, space)
        .map_err(|e| format!("Coordinate unavailable: {e:?}"))?;
    clipboard.write(&formatted.text).map_err(|e| format!("Could not copy coordinates: {e}"))?;
    let text = formatted.text.clone();
    record(formatted);
    Ok(Some(text))
}

#[cfg(test)]
fn finish(
    outcome: CaptureOutcome,
    space: CoordinateSpace,
    current: bool,
    clipboard: &mut dyn Clipboard,
    record: impl FnOnce(FormattedCoordinate),
) -> Result<Option<String>, String> {
    if !current { return Ok(None); }
    match outcome {
        CaptureOutcome::Captured(sample) => publish(&sample, space, true, clipboard, record),
        CaptureOutcome::Failed(error) => Err(error),
        CaptureOutcome::Cancelled | CaptureOutcome::Shutdown => Ok(None),
    }
}

fn notify_coordinate(message: String, root: &RootWindow, cx: &mut Context<RootWindow>) {
    use gpui_kit::component::notification::{Notification, NotificationDelivery};
    if let Some(window) = root.root_window {
        let _ = window.update(cx, |_, window, app| {
            window.push_notification(Notification::info(message).delivery(NotificationDelivery::InApp), app);
        });
    }
}

impl Pick {
    fn restore(&mut self, visibility: &RootVisibility, native: Option<NativeWindow>) -> Result<(), String> {
        let Some(parking) = &mut self.parking else { return Ok(()); };
        if native != Some(self.root) || !native_window_is_valid(self.root) {
            self.publish = false;
            parking.commit_hidden();
        } else if !visibility.is_current(self.revision, self.visible) {
            self.publish = false;
            parking.restore_if_still_parked()?;
        } else {
            parking.restore()?;
            if visibility.is_current(self.revision, self.visible) {
                set_native_window_visible(self.root, self.visible)?;
            } else {
                self.publish = false;
            }
        }
        Ok(())
    }
}

impl RootWindow {
    pub(super) fn begin_coordinate_pick(
        &mut self,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.coordinate_commands.is_busy() { return Ok(()); }
        self.recording.admit_capture()?;
        if self.pinboard_host.is_busy() || self.screen_draw_host.is_busy()
            || self.ocr_session.is_some() || self.color_pick.is_busy()
            || self.screenshot_countdown.is_busy() || self.image_crop_screenshot.is_some()
            || self.mkmacro_region_overlay.get().is_some_and(|owner| owner.has_pending_selector())
            || multi_launcher::hotkey::launcher_invocation::exclusive_owners() != 0
        {
            return Err("Finish the current screen capture before picking coordinates.".into());
        }
        if self.coordinate_hud_probe_pending || window.has_active_dialog(cx) {
            return Err("Finish the current launcher operation before picking coordinates.".into());
        }
        let root = self.native_window.filter(|native| {
            self.root_window.is_some_and(|root| root.window_id() == window.window_handle().window_id())
                && checked_native_window(window).ok().flatten() == Some(*native)
                && native_window_is_valid(*native) && self.floating_workspace_host_is_current()
        }).ok_or("The launcher window is unavailable for coordinate picking.")?;
        if self.mkmacro_position_picker_active(cx) || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return Err("Finish the current screen selection or dialog before picking coordinates.".into());
        }
        let revision = self.root_visibility.request_revision.load(Ordering::Acquire);
        let visible = self.root_visibility.visible.load(Ordering::Acquire);
        if visible && (current_foreground_identity() != Some(root.identity) || !native_window_is_visible(root)?) {
            return Err("Activate the launcher before picking coordinates.".into());
        }
        let space = self.coordinate_hud_probe_controller.try_lock()
            .map_err(|_| "Coordinate settings are busy.")?.preferences().space;
        let authority = Authority::capture(self)?;
        if !authority.current() { return Err("Coordinate request was superseded.".into()); }
        let mut controller = CoordinateCaptureController::new(Arc::new(NativeCoordinateCaptureRuntime));
        // Park before installing the native hook. A failed begin still owns restoration.
        let parking = if visible {
            use multi_launcher::mkmacro::screen::ScreenCaptureBackend;
            let desktop = multi_launcher::mkmacro::screen::WindowsScreenCaptureBackend::system()
                .virtual_desktop().map_err(|e| format!("Could not locate virtual desktop: {e}"))?;
            Some(LauncherParkingTransaction::begin(revision, root.identity.hwnd, desktop)?)
        } else { None };
        let mut outcome = None;
        let hidden = if visible { set_native_window_visible(root, false) } else { Ok(()) };
        let parked_foreground = current_foreground_identity();
        let id = match hidden.and_then(|()| controller.begin()) {
            Ok(id) => Some(id),
            Err(error) => {
                while controller.take_completed().is_some() {}
                outcome = Some(CaptureOutcome::Failed(error));
                None
            }
        };
        // The transaction uses the visibility revision as its generation.
        self.coordinate_commands.capture = Some(Pick {
            id, space, root, revision, visible, parking, parked_foreground,
            search_epoch: self.search_command_epoch,
            query: self.query.read(cx).value().to_string(),
            publish: true, outcome, restore_error: None, controller, authority, permit,
        });
        cx.spawn_in(window, async move |root, cx| {
            loop {
                let again = root.update_in(cx, |root, _, cx| root.poll_coordinate_pick(id, cx))
                    .unwrap_or(false);
                if !again { break; }
                cx.background_executor().timer(Duration::from_millis(25)).await;
            }
        }).detach();
        Ok(())
    }

    fn poll_coordinate_pick(&mut self, id: Option<CaptureSessionId>, cx: &mut Context<Self>) -> bool {
        let Some(pick) = self.coordinate_commands.capture.as_mut().filter(|p| p.id == id) else { return false; };
        if self.native_window != Some(pick.root) || !native_window_is_valid(pick.root)
            || !self.root_visibility.is_current(pick.revision, pick.visible)
            || self.restart_admission.is_fenced()
            || self.search_command_epoch != pick.search_epoch
            || self.query.read(cx).value().as_str() != pick.query
            || multi_launcher::hotkey::launcher_invocation::exclusive_owners()
                & !(multi_launcher::hotkey::launcher_invocation::ExclusiveOwner::CoordinatePick as u32) != 0
        {
            pick.publish = false;
            pick.authority.revoke();
            pick.controller.cancel();
        } else if pick.visible && pick.outcome.is_none()
            && (native_window_is_visible(pick.root).unwrap_or(true)
                || !pick.parking.as_ref().is_some_and(|p| p.verify().unwrap_or(false)))
        {
            pick.publish = false;
            pick.authority.revoke();
            pick.controller.cancel();
        }
        pick.controller.poll();
        while let Some(status) = pick.controller.take_completed() {
            if Some(status.session_id) == id { pick.outcome = status.outcome; }
        }
        if pick.controller.is_active() || pick.outcome.is_none() { return true; }
        if let Err(error) = pick.restore(&self.root_visibility, self.native_window) {
            if pick.restore_error.as_ref() != Some(&error) {
                self.launcher_search_error = Some(format!("Could not restore launcher after coordinate picking: {error}"));
                pick.restore_error = Some(error);
                cx.notify();
            }
            return true;
        }
        let Some(mut pick) = self.coordinate_commands.capture.take() else { return false; };
        let foreground = current_foreground_identity();
        let current = pick.publish && !self.restart_admission.is_fenced()
            && self.root_visibility.is_current(pick.revision, pick.visible)
            && self.native_window == Some(pick.root) && native_window_is_valid(pick.root)
            && self.search_command_epoch == pick.search_epoch
            && self.query.read(cx).value().as_str() == pick.query
            && (!pick.visible || foreground == Some(pick.root.identity) || foreground == pick.parked_foreground);
        if !current {
            pick.authority.revoke();
            cx.notify();
            return false;
        }
        if pick.visible && foreground != Some(pick.root.identity)
            && activate_native_window(pick.root).is_err()
        {
            pick.authority.revoke();
            cx.notify();
            return false;
        }
        let Some(outcome) = pick.outcome.take() else { return false; };
        if let CaptureOutcome::Captured(sample) = outcome {
            let authority = pick.authority;
            let worker_authority = authority.clone();
            let controller = self.coordinate_hud_probe_controller.clone();
            let space = pick.space;
            let permit = pick.permit;
            self.coordinate_commands.publishing = Some(authority);
            cx.spawn(async move |root, cx| {
                let _permit = permit;
                let result = cx.background_executor().spawn(async move {
                    let Ok(controller) = controller.lock() else {
                        return Err("Coordinate controller unavailable.".to_owned());
                    };
                    if !worker_authority.claim() { return Ok(None); }
                    let current = || worker_authority.current();
                    let result = publish(&sample, space, current(), &mut SystemClipboard(&current),
                        |value| controller.record_successful_copy(value));
                    if result.is_err() && !current() { Ok(None) } else { result }
                }).await;
                let _ = root.update(cx, |root, cx| {
                    let authority = root.coordinate_commands.publishing.take();
                    if authority.as_ref().is_some_and(Authority::current) {
                        match result {
                            Ok(Some(text)) => notify_coordinate(format!("Copied {text}"), root, cx),
                            Ok(None) => {}
                            Err(error) => root.launcher_search_error = Some(error),
                        }
                    }
                    cx.notify();
                });
            }).detach();
        } else if let CaptureOutcome::Failed(error) = outcome {
            self.launcher_search_error = Some(error);
        }
        cx.notify();
        false
    }

    pub(super) fn execute_coordinate_command(
        &mut self,
        command: Command,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            Command::Pick => {
                self.launcher_search_error = self.begin_coordinate_pick(permit, window, cx).err();
            }
            Command::Cancel => self.coordinate_commands.cancel(),
            command => {
                if self.coordinate_hud_probe_pending || self.coordinate_hud_probe_closing.load(Ordering::Acquire) {
                    self.launcher_search_error = Some("Coordinate settings are busy.".into());
                    return;
                }
                let authority = match Authority::capture(self) {
                    Ok(authority) if authority.current() => authority,
                    Ok(_) => return,
                    Err(error) => { self.launcher_search_error = Some(error); return; }
                };
                self.coordinate_hud_probe_pending = true;
                let controller = self.coordinate_hud_probe_controller.clone();
                let closing = self.coordinate_hud_probe_closing.clone();
                let path = self.settings_path.clone();
                cx.spawn(async move |root, cx| {
                    let _permit = permit;
                    let worker_authority = authority.clone();
                    let result = cx.background_executor().spawn(async move {
                        if closing.load(Ordering::Acquire) { return Err("Launcher is closing.".into()); }
                        let mut controller = controller.lock().map_err(|_| "Coordinate controller unavailable.")?;
                        let current = || worker_authority.current() && !closing.load(Ordering::Acquire);
                        if !worker_authority.claim() || !current() { return Ok(String::new()); }
                        execute_command(&mut controller, &path, command, &current)
                    }).await;
                    let _ = root.update(cx, |root, cx| {
                        root.coordinate_hud_probe_pending = false;
                        if !authority.current() { cx.notify(); return; }
                        match result {
                            Ok(status) => {
                                if status.starts_with("Copied ") || status.len() > 100 {
                                    notify_coordinate(status.clone(), root, cx);
                                }
                                root.coordinate_hud_probe_status = status;
                                root.launcher_search_error = None;
                            }
                            Err(error) => root.launcher_search_error = Some(error),
                        }
                        cx.notify();
                    });
                }).detach();
            }
        }
        cx.notify();
    }
}

fn execute_command(
    controller: &mut CoordinateToolController, path: &str, command: Command,
    current: &dyn Fn() -> bool,
) -> Result<String, String> {
    use Command::*;
    let mut update = None;
    match command {
        ToggleHud => controller.set_hud_enabled(!controller.runtime_state().hud_enabled())?,
        SetHudEnabled(enabled) => controller.set_hud_enabled(enabled)?,
        ToggleCrosshair => controller.set_crosshair_enabled(!controller.runtime_state().crosshair_enabled())?,
        SetCrosshairEnabled(enabled) => controller.set_crosshair_enabled(enabled)?,
        ToggleHalo => controller.set_halo_enabled(!controller.runtime_state().halo_enabled())?,
        SetHaloEnabled(enabled) => controller.set_halo_enabled(enabled)?,
        ToggleZoom => controller.set_zoom_enabled(!controller.runtime_state().zoom_enabled())?,
        SetZoomEnabled(enabled) => controller.set_zoom_enabled(enabled)?,
        ToggleClick => controller.set_click_enabled(!controller.runtime_state().click_enabled())?,
        SetClickEnabled(enabled) => controller.set_click_enabled(enabled)?,
        EffectsOff => controller.disable_effects()?,
        Freeze => controller.freeze(),
        Unfreeze => controller.unfreeze(),
        Copy => {
            let sample = controller.sample_for_copy()?;
            return publish(&sample, controller.preferences().space, current(), &mut SystemClipboard(current),
                |value| controller.record_successful_copy(value))
                .map(|text| text.map(|text| format!("Copied {text}")).unwrap_or_default());
        }
        SetSpace(value) => update = Some(Preference::Space(value)),
        SetHudDetail(value) => update = Some(Preference::Detail(value)),
        SetOffset(value) => update = Some(Preference::Offset(value)),
        SetCrosshairColor(value) => update = Some(Preference::Color(value)),
        SetCrosshairThickness(value) => update = Some(Preference::Thickness(value)),
        SetCrosshairLength(value) => update = Some(Preference::Length(value)),
        SetCrosshairGap(value) => update = Some(Preference::Gap(value)),
        SetCrosshairOpacity(value) => update = Some(Preference::Opacity(value)),
        SetGuides(value) => update = Some(Preference::Guides(value)),
        SetContrast(value) => update = Some(Preference::Contrast(value)),
        Invalid { error, .. } => return Err(error),
        Settings | Pick | Cancel => return Err("This command requires the launcher host.".into()),
        Help | HudHelp | CrosshairHelp | HaloHelp | ZoomHelp | ClickHelp => {
            return Ok(multi_launcher::commands::handlers::coordinate_help(&command)
                .unwrap_or_default().to_owned());
        }
    }
    if let Some(update) = update {
        let saved = multi_launcher::settings::Settings::update(path, |settings| {
            anyhow::ensure!(current(), "Coordinate request was superseded.");
            update.apply(&mut settings.coordinate_tool);
            settings.coordinate_tool = settings.coordinate_tool.clone().normalized();
            Ok(())
        }).map_err(|error| format!("Could not save coordinate preferences: {error}"))?;
        controller.set_preferences(saved.coordinate_tool)?;
    }
    Ok("Coordinate command completed.".into())
}

enum Preference {
    Space(CoordinateSpace),
    Detail(multi_launcher::coordinate_tool::HudDetail),
    Offset(multi_launcher::coordinate_tool::CoordinateOffset),
    Color(multi_launcher::coordinate_tool::CrosshairColor),
    Thickness(i32),
    Length(i32),
    Gap(i32),
    Opacity(f32),
    Guides(bool),
    Contrast(bool),
}

impl Preference {
    fn apply(self, preferences: &mut CoordinateToolPreferences) {
        match self {
            Self::Space(value) => preferences.space = value,
            Self::Detail(value) => preferences.hud_detail = value,
            Self::Offset(value) => preferences.cursor_offset = value,
            Self::Color(value) => preferences.crosshair.color = value,
            Self::Thickness(value) => preferences.crosshair.thickness = value,
            Self::Length(value) => preferences.crosshair.arm_length = value,
            Self::Gap(value) => preferences.crosshair.center_gap = value,
            Self::Opacity(value) => preferences.crosshair.opacity = value,
            Self::Guides(value) => preferences.crosshair.virtual_desktop_guides = value,
            Self::Contrast(value) => preferences.crosshair.high_contrast_outline = value,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{claim_current, finish, publish, Clipboard};
    use super::super::external_launch::EffectGate;
    use multi_launcher::coordinate_tool::{
        CaptureOutcome, CaptureSessionId, CoordinateCaptureController, CoordinateSample, CoordinateSpace,
        ForegroundClientGeometry, MonitorGeometry, MonitorId, PhysicalPoint, PhysicalRect,
    };
    use multi_launcher::coordinate_tool::capture::{
        CaptureControl, CapturePhase, CaptureRuntime, CaptureUpdatePublisher,
    };
    use std::sync::mpsc;
    use std::sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering}};
    use std::time::Duration;

    #[derive(Default)]
    struct FakeClipboard {
        text: String,
        fail: bool,
    }

    impl Clipboard for FakeClipboard {
        fn write(&mut self, text: &str) -> Result<(), String> {
            if self.fail { return Err("clipboard busy".into()); }
            self.text = text.into();
            Ok(())
        }
    }

    fn sample() -> CoordinateSample {
        let bounds = PhysicalRect::new(-100, 0, 100, 100).unwrap();
        CoordinateSample::new(
            PhysicalPoint::new(-30, 25), Some(bounds),
            Some(MonitorGeometry {
                id: MonitorId::new("test"), bounds, work_area: bounds, effective_dpi: None,
            }),
            Some(ForegroundClientGeometry::new(PhysicalPoint::new(-50, 10), None)),
        )
    }

    #[test]
    fn pick_uses_frozen_space_and_records_only_successful_admitted_writes() {
        let mut clipboard = FakeClipboard { text: "old".into(), fail: false };
        let mut history = Vec::new();
        let space_at_begin = CoordinateSpace::Monitor;
        let _new_settings_space = CoordinateSpace::ForegroundClient;
        assert_eq!(finish(CaptureOutcome::Captured(sample()), space_at_begin, true,
            &mut clipboard, |value| history.push(value)).unwrap(), Some("70,25".into()));
        assert_eq!(clipboard.text, "70,25");
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].space, space_at_begin);

        for outcome in [
            CaptureOutcome::Captured(sample()), CaptureOutcome::Cancelled,
            CaptureOutcome::Shutdown, CaptureOutcome::Failed("late failure".into()),
        ] {
            assert_eq!(finish(outcome, space_at_begin, false, &mut clipboard,
                |value| history.push(value)).unwrap(), None);
        }
        assert_eq!(clipboard.text, "70,25");
        assert_eq!(history.len(), 1);
        clipboard.fail = true;
        assert!(finish(CaptureOutcome::Captured(sample()), space_at_begin, true, &mut clipboard,
            |value| history.push(value)).is_err());
        assert_eq!(clipboard.text, "70,25");
        assert_eq!(history.len(), 1);
    }

    #[test]
    fn unavailable_space_and_failed_or_cancelled_capture_do_not_write() {
        let mut clipboard = FakeClipboard { text: "old".into(), fail: false };
        let no_geometry = CoordinateSample::new(PhysicalPoint::new(1, 2), None, None, None);
        assert!(finish(CaptureOutcome::Captured(no_geometry), CoordinateSpace::Monitor, true,
            &mut clipboard, |_| panic!("unexpected history")).is_err());
        assert!(finish(CaptureOutcome::Failed("native failure".into()), CoordinateSpace::Desktop, true,
            &mut clipboard, |_| panic!("unexpected history")).is_err());
        assert_eq!(finish(CaptureOutcome::Cancelled, CoordinateSpace::Desktop, true,
            &mut clipboard, |_| panic!("unexpected history")).unwrap(), None);
        assert_eq!(clipboard.text, "old");
    }

    struct DrainingRuntime {
        entered: mpsc::Sender<()>,
        release: std::sync::Mutex<mpsc::Receiver<()>>,
    }

    impl CaptureRuntime for DrainingRuntime {
        fn run_session(&self, _: CaptureSessionId, _: CaptureControl, updates: CaptureUpdatePublisher) -> CaptureOutcome {
            updates.publish_phase(CapturePhase::Draining);
            self.entered.send(()).unwrap();
            self.release.lock().unwrap().recv().unwrap();
            CaptureOutcome::Captured(sample())
        }
    }

    #[test]
    fn repeated_begin_and_cancel_keep_the_same_owner_until_release() {
        let (entered, started) = mpsc::channel();
        let (release, wait) = mpsc::channel();
        let runtime = Arc::new(DrainingRuntime { entered, release: std::sync::Mutex::new(wait) });
        let mut controller = CoordinateCaptureController::new(runtime);
        let id = controller.begin().unwrap();
        started.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(controller.begin().unwrap(), id);
        assert!(controller.cancel());
        assert!(controller.is_active());
        assert_eq!(controller.begin().unwrap(), id);
        release.send(()).unwrap();
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while controller.is_active() && std::time::Instant::now() < deadline {
            controller.poll();
            std::thread::yield_now();
        }
        assert!(!controller.is_active());
        let status = controller.take_completed().unwrap();
        assert_eq!(status.session_id, id);
        let mut clipboard = FakeClipboard::default();
        assert_eq!(finish(status.outcome.unwrap(), CoordinateSpace::Desktop, false, &mut clipboard,
            |_| panic!("cancelled result must not record")).unwrap(), None);
        assert!(clipboard.text.is_empty());
    }

    #[test]
    fn coordinate_claim_checks_stale_authority_without_relocking_restart_admission() {
        use super::{Authority, ForegroundIdentity, NativeWindow, RestartAdmission, RootVisibility};
        let admission = Arc::new(RestartAdmission::default());
        let authority = Authority {
            native: NativeWindow { identity: ForegroundIdentity { hwnd: 0, process_id: 0, thread_id: 0 } },
            visibility: RootVisibility::new(),
            revision: 1,
            visible: true,
            foreground: None,
            generation: Arc::new(AtomicU64::new(0)),
            generation_value: 0,
            epoch: Arc::new(AtomicU64::new(0)),
            epoch_value: 0,
            admission: admission.clone(),
            allowed: Arc::new(AtomicBool::new(true)),
            gate: Arc::new(EffectGate::default()),
        };
        // A stale visibility revision rejects before touching the desktop.
        authority.visibility.active.store(true, Ordering::Release);
        let (send, receive) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            let accepted = authority.claim();
            send.send((accepted, authority)).unwrap();
        });
        let (accepted, authority) = receive.recv_timeout(Duration::from_secs(2))
            .expect("coordinate claim blocked on restart admission");
        worker.join().unwrap();
        assert!(!accepted);
        assert!(!authority.gate.is_entered());
        assert!(admission.is_ready());
        admission.fence();
        assert!(!authority.claim());
        assert!(!authority.gate.is_entered());
    }

    #[test]
    fn delayed_copy_cannot_claim_after_search_or_visibility_changes() {
        let epoch = Arc::new(AtomicU64::new(3));
        let visible = Arc::new(AtomicBool::new(true));
        let gate = Arc::new(EffectGate::default());
        let (release, wait) = mpsc::channel();
        let worker_epoch = epoch.clone();
        let worker_visible = visible.clone();
        let worker_gate = gate.clone();
        let worker = std::thread::spawn(move || {
            wait.recv().unwrap();
            let current = || worker_epoch.load(Ordering::Acquire) == 3
                && worker_visible.load(Ordering::Acquire);
            let mut clipboard = FakeClipboard { text: "old".into(), fail: false };
            if claim_current(&worker_gate, current) {
                publish(&sample(), CoordinateSpace::Desktop, current(), &mut clipboard,
                    |_| panic!("stale copy must not record")).unwrap();
            }
            clipboard.text
        });
        epoch.store(4, Ordering::Release);
        visible.store(false, Ordering::Release);
        release.send(()).unwrap();
        assert_eq!(worker.join().unwrap(), "old");
        assert!(!gate.is_entered());
        assert!(claim_current(&gate, || true));
        assert!(!claim_current(&gate, || true));
    }
}
