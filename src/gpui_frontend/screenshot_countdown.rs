use super::{
    ActivationSource, App, CommandInvocation, Context, InstalledSearchRoute, NativeWindow, Ordering,
    RestartAdmission, RootVisibility, RootWindow, Window, capture_foreground_identity,
    classify_installed_search_command, current_foreground_identity, native_window_is_valid,
    native_window_is_visible, set_native_window_visible,
};
use crate::gpui_restart::EffectPermit;
use multi_launcher::actions::{Action, screenshot::WindowCaptureTarget};
use multi_launcher::commands::{
    ScreenshotDelay, ScreenshotDestination, ScreenshotMarkup, ScreenshotMode,
};
use multi_launcher::gui::screenshot_capture::{
    ScreenshotCaptureCompletion, ScreenshotCaptureOwner, ScreenshotCapturePhase,
    ScreenshotRequestId,
};
use multi_launcher::gui::screenshot_countdown::{
    CountdownEvent, NATIVE_POLL_INTERVAL, ScreenshotCountdownPresentation,
};
use multi_launcher::launcher_parking::LauncherParkingTransaction;
use multi_launcher::settings::PluginMembershipTarget;
use multi_launcher::universal_actions::RootLauncherPolicy;
use std::{
    sync::{Arc, Weak, atomic::AtomicBool},
    time::Instant,
};

pub(super) const WAIT: &str = "Wait for screenshot capture to finish, or cancel it.";
pub(super) const MEMBERSHIP_UNAVAILABLE: &str =
    "Screenshot is disabled or its membership is being reconciled.";

fn membership_enabled(
    enabled: Option<&std::collections::HashSet<String>>,
    capabilities: Option<&std::collections::HashMap<String, Vec<String>>>,
    pending: Option<PluginMembershipTarget>,
    uncertain: bool,
) -> bool {
    !uncertain
        && pending != Some(PluginMembershipTarget::Screenshot)
        && enabled.is_none_or(|plugins| plugins.contains("screenshot"))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, "screenshot")
}

/// Screenshot's command catalog includes query guides and the direct region
/// markup capture. Both must retain the stock action and presentation.
pub(super) fn is_cached_command_action(action: &Action) -> bool {
    multi_launcher::plugin::Plugin::commands(&multi_launcher::plugins::screenshot::ScreenshotPlugin)
        .iter().any(|candidate| candidate == action)
}

pub(super) fn cached_command_current(action: &Action, commands: &[Action]) -> bool {
    is_cached_command_action(action) && commands.contains(action)
}

pub(super) fn published_action_supported(action: &Action) -> bool {
    action.args.is_none()
        && multi_launcher::commands::parse_action(action)
            .ok()
            .is_some_and(|command| {
                matches!(
                    classify_installed_search_command(&command, ActivationSource::Enter),
                    Ok(InstalledSearchRoute::ScreenshotCapture(
                        ScreenshotMode::Window | ScreenshotMode::Desktop | ScreenshotMode::Region,
                        _,
                        _,
                    ) | InstalledSearchRoute::ScreenshotSchedule(
                        _,
                        ScreenshotMode::Window | ScreenshotMode::Desktop | ScreenshotMode::Region,
                        _,
                        _,
                    ) | InstalledSearchRoute::ScreenshotCancel)
                )
            })
}

struct CaptureSession {
    id: ScreenshotRequestId,
    root: NativeWindow,
    revision: u64,
    park_launcher: bool,
    parking: Option<LauncherParkingTransaction<ScreenshotRequestId>>,
    completion: Option<ScreenshotCaptureCompletion>,
    _permit: EffectPermit,
}

#[derive(Default)]
pub(super) struct DelayedScreenshot {
    capture: ScreenshotCaptureOwner,
    countdown: ScreenshotCountdownPresentation,
    session: Option<CaptureSession>,
    note_region: Weak<AtomicBool>,
}

impl Drop for DelayedScreenshot {
    fn drop(&mut self) {
        self.capture.shutdown();
        self.countdown.shutdown();
    }
}

impl DelayedScreenshot {
    pub(super) fn is_busy(&self) -> bool {
        self.session.is_some() || self.note_region.strong_count() != 0
    }

    pub(super) fn begin_note_region(&mut self) -> Result<Arc<AtomicBool>, String> {
        if self.is_busy() {
            return Err(WAIT.into());
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        self.note_region = Arc::downgrade(&cancelled);
        Ok(cancelled)
    }

    fn cancel(&mut self) -> bool {
        let note_cancelled = self.note_region.upgrade()
            .is_some_and(|signal| !signal.swap(true, Ordering::AcqRel));
        let cancelled = self.capture.cancel() || note_cancelled;
        let dropped_completion = self
            .session
            .as_mut()
            .is_some_and(|session| session.completion.take().is_some());
        if let Some(id) = self.countdown.request_id() {
            let _ = self.countdown.request_close(id, &());
        }
        cancelled || dropped_completion
    }

    fn poll(
        &mut self,
        now: Instant,
        root_visibility: &RootVisibility,
        restart_admission: &RestartAdmission,
    ) -> Result<(), String> {
        let Some(session) = self.session.as_mut() else {
            return Ok(());
        };
        if let Some(completion) = self.capture.tick(now, &()) {
            session.completion = Some(completion);
        }
        let countdown_event = if session.park_launcher {
            self.countdown
                .poll_native(&(), Some(session.root.identity.hwnd), now)
        } else {
            None
        };
        match countdown_event {
            Some(CountdownEvent::Cancel(id) | CountdownEvent::NativeClosed(id))
                if id == session.id =>
            {
                self.cancel();
                return Ok(());
            }
            Some(CountdownEvent::Failed(id, error)) if id == session.id => return Err(error),
            _ => {}
        }

        let Some(snapshot) = self.capture.snapshot() else {
            if session.park_launcher
                && let Some(id) = self.countdown.request_id()
            {
                self.countdown.request_close(id, &())?;
            }
            return Ok(());
        };
        if snapshot.request_id != session.id
            || snapshot.phase != ScreenshotCapturePhase::AwaitingPresentation
        {
            return Ok(());
        }
        if session.park_launcher {
            if session.parking.is_none() && self.countdown.visible_acknowledged(session.id) {
                session.park()?;
                self.countdown.request_hide(session.id, &(), now)?;
            }
            if !self.countdown.hidden_acknowledged(session.id) {
                return Ok(());
            }

            if native_window_is_visible(session.root)?
                || !session
                    .parking
                    .as_ref()
                    .map(|parking| parking.verify())
                    .transpose()?
                    .unwrap_or(false)
            {
                return Err("Launcher capture-safe parking could not be verified".into());
            }
        } else if !root_visibility.is_current(session.revision, true)
            || restart_admission.is_fenced()
            || !native_window_is_valid(session.root)
            || !native_window_is_visible(session.root)?
            || current_foreground_identity() != Some(session.root.identity)
        {
            return Err(
                "The owned launcher lost its foreground before Region capture began".into(),
            );
        }
        let mut excluded = if session.park_launcher {
            vec![session.root.identity.hwnd]
        } else {
            Vec::new()
        };
        if session.park_launcher {
            if let Some(hwnd) = self.countdown.hwnd(session.id) {
                excluded.push(hwnd);
            }
        }
        match snapshot.mode {
            ScreenshotMode::Window => {
                let target = capture_foreground_identity()
                    .filter(|identity| identity.process_id != std::process::id())
                    .ok_or_else(|| {
                        "There is no checked external foreground window to capture".to_owned()
                    })?;
                self.capture.grant_for_window_target(
                    session.id,
                    now,
                    &(),
                    excluded,
                    WindowCaptureTarget {
                        hwnd: target.hwnd,
                        process_id: target.process_id,
                    },
                )?;
            }
            ScreenshotMode::Desktop | ScreenshotMode::Region => self
                .capture
                .grant_presentation_excluding(session.id, now, &(), excluded)?,
        }
        if session.park_launcher {
            self.countdown.request_close(session.id, &())?;
        }
        Ok(())
    }
}

impl CaptureSession {
    #[cfg(windows)]
    fn park(&mut self) -> Result<(), String> {
        use multi_launcher::mkmacro::screen::{ScreenCaptureBackend, WindowsScreenCaptureBackend};

        let desktop = WindowsScreenCaptureBackend::system()
            .virtual_desktop()
            .map_err(|error| error.to_string())?;
        let parking = LauncherParkingTransaction::begin(self.id, self.root.identity.hwnd, desktop)?;
        if !parking.verify()? {
            return Err("Launcher did not reach capture-safe parking".into());
        }
        self.parking = Some(parking);
        // Hide releases foreground if Search was still active. The countdown is
        // nonactivating and is separately checked before any pixels are read.
        set_native_window_visible(self.root, false)
    }

    #[cfg(not(windows))]
    fn park(&mut self) -> Result<(), String> {
        Err("Delayed screenshot capture requires Windows native presentation".into())
    }

    fn restore(&mut self, revision_current: bool) -> Result<(), String> {
        let Some(mut parking) = self.parking.take() else {
            return Ok(());
        };
        if !native_window_is_valid(self.root) {
            parking.commit_hidden();
            return Err(
                "The checked launcher window disappeared before screenshot retirement".into(),
            );
        }
        if revision_current {
            parking.restore()?;
            set_native_window_visible(self.root, true)?;
        } else {
            // A newer visibility request owns the native visibility and any
            // placement it has already applied.
            parking.restore_if_still_parked()?;
        }
        Ok(())
    }
}

impl RootWindow {
    pub(super) fn screenshot_membership_enabled(&self) -> bool {
        !self.pending_search_save.pending_for("screenshot") && membership_enabled(
            self.enabled_plugins.as_ref(),
            self.enabled_capabilities.as_ref(),
            self.plugin_membership_pending,
            self.plugin_membership_uncertain,
        )
    }

    pub(super) fn screenshot_cached_command_current(&self, action: &Action) -> bool {
        self.screenshot_membership_enabled()
            && cached_command_current(action, &self.search_catalog.commands)
    }

    pub(super) fn screenshot_membership_blocked(&self, cx: &App) -> bool {
        self.screenshot_countdown.is_busy()
            || self.screenshot_countdown.capture.is_busy()
            || self.screenshot_countdown.countdown.is_busy()
            || self.settings_screenshot.as_ref().is_some_and(|view| {
                let view = view.read(cx);
                view.busy() || view.dirty()
            })
    }

    pub(super) fn schedule_screenshot_editor(
        &mut self,
        delay: ScreenshotDelay,
        mode: ScreenshotMode,
        destination: ScreenshotDestination,
        markup: ScreenshotMarkup,
        invocation: CommandInvocation,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        self.start_screenshot_editor_capture(
            Some(delay),
            mode,
            destination,
            markup,
            invocation,
            permit,
            window,
            cx,
        )
    }

    pub(super) fn capture_region_screenshot_editor(
        &mut self,
        mode: ScreenshotMode,
        destination: ScreenshotDestination,
        markup: ScreenshotMarkup,
        invocation: CommandInvocation,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if mode != ScreenshotMode::Region {
            return Err(
                "The asynchronous immediate screenshot route is reserved for Region".into(),
            );
        }
        self.start_screenshot_editor_capture(
            None,
            mode,
            destination,
            markup,
            invocation,
            permit,
            window,
            cx,
        )
    }

    fn start_screenshot_editor_capture(
        &mut self,
        delay: Option<ScreenshotDelay>,
        mode: ScreenshotMode,
        destination: ScreenshotDestination,
        markup: ScreenshotMarkup,
        invocation: CommandInvocation,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.screenshot_membership_enabled() {
            return Err(MEMBERSHIP_UNAVAILABLE.into());
        }
        self.ensure_screenshot_settings_reconciled()?;
        if self.coordinate_commands.is_busy() { return Err(super::coordinate_commands::WAIT.into()); }
        if self.ocr_session.is_some() {
            return Err(super::ocr_selection::WAIT.into());
        }
        if self.color_pick.is_busy() {
            return Err(super::color_pick::WAIT.into());
        }
        if self.image_crop_screenshot.is_some() {
            return Err(super::image_crop::SCREENSHOT_BUSY.into());
        }
        if self.screenshot_countdown.is_busy() {
            return Err(WAIT.to_owned());
        }
        let native = self
            .native_window
            .filter(|native| native_window_is_valid(*native))
            .ok_or_else(|| "The launcher has no checked native window target".to_owned())?;
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        if self.restart_admission.is_fenced()
            || !self.root_visibility.is_current(revision, true)
            || self
                .root_window
                .is_none_or(|root| root.window_id() != window.window_handle().window_id())
            || !window.is_window_active()
            || current_foreground_identity() != Some(native.identity)
            || !native_window_is_visible(native)?
        {
            return Err("Activate the owned launcher window before capturing a screenshot".into());
        }
        let history_query = self.screenshot_history_query(&invocation, cx);
        let now = Instant::now();
        let delayed = &mut self.screenshot_countdown;
        delayed
            .capture
            .attach_activity_center(self.activity_center.clone());
        let id = if let Some(delay) = delay {
            delayed.capture.schedule_for_window_target(
                delay,
                mode,
                destination,
                markup,
                &invocation,
                &history_query,
                RootLauncherPolicy::PreserveOrdinaryState,
                now,
                &(),
                None,
            )?
        } else {
            delayed.capture.schedule_immediate_for_window_target(
                mode,
                destination,
                markup,
                &invocation,
                &history_query,
                RootLauncherPolicy::PreserveOrdinaryState,
                now,
                &(),
                None,
            )?
        };
        let snapshot = delayed
            .capture
            .snapshot()
            .ok_or_else(|| "The delayed screenshot request was not retained".to_owned())?;
        let park_launcher = delay.is_some();
        if park_launcher {
            if let Err(error) = delayed.countdown.begin(snapshot, now) {
                delayed.capture.cancel();
                return Err(error);
            }
        }
        delayed.session = Some(CaptureSession {
            id,
            root: native,
            revision,
            park_launcher,
            parking: None,
            completion: None,
            _permit: permit,
        });

        cx.spawn_in(window, async move |root, cx| {
            loop {
                if !root
                    .update_in(cx, |root, _, cx| root.poll_screenshot_capture(id, cx))
                    .unwrap_or(false)
                {
                    break;
                }
                cx.background_executor().timer(NATIVE_POLL_INTERVAL).await;
            }
        })
        .detach();
        Ok(())
    }

    pub(super) fn cancel_delayed_screenshot_editor(&mut self) -> Result<(), String> {
        if self.screenshot_countdown.cancel() {
            Ok(())
        } else {
            Err("No screenshot capture is pending".into())
        }
    }

    fn poll_screenshot_capture(&mut self, id: ScreenshotRequestId, cx: &mut Context<Self>) -> bool {
        let delayed = &mut self.screenshot_countdown;
        let Some(session) = delayed.session.as_ref().filter(|session| session.id == id) else {
            return false;
        };
        let current = self.native_window == Some(session.root)
            && native_window_is_valid(session.root)
            && self.root_visibility.is_current(session.revision, true)
            && !self.restart_admission.is_fenced();
        if !current {
            delayed.cancel();
        }
        if let Err(error) = delayed.poll(
            Instant::now(),
            &self.root_visibility,
            &self.restart_admission,
        ) {
            delayed.cancel();
            self.launcher_search_error = Some(format!("Screenshot capture failed: {error}"));
            cx.notify();
        }
        if delayed.capture.is_busy() || delayed.countdown.is_busy() {
            return true;
        }
        let Some(mut session) = delayed.session.take() else {
            return false;
        };
        let result = session.restore(current).and_then(|_| {
            if !current {
                return Ok(());
            }
            let Some(completion) = session.completion.take() else {
                return Ok(());
            };
            if let Some(error) = completion.error {
                return Err(error);
            }
            let Some(image) = completion.image else {
                return Ok(());
            };
            self.deliver_screenshot_capture(
                image,
                completion.destination,
                completion.markup,
                completion.invocation,
                completion.history_query,
                cx,
            )
        });
        if let Err(error) = result {
            self.launcher_search_error = Some(error);
        }
        cx.notify();
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{DelayedScreenshot, PluginMembershipTarget, cached_command_current, membership_enabled};
    use multi_launcher::plugin::Plugin;
    use std::collections::{HashMap, HashSet};

    #[::core::prelude::v1::test]
    fn cached_screenshot_requires_exact_stock_catalog_entry() {
        let commands = multi_launcher::plugins::screenshot::ScreenshotPlugin.commands();
        assert_eq!(commands.len(), 5);
        for command in &commands {
            assert!(cached_command_current(command, &commands));
            assert!(!cached_command_current(command, &[]));
            let mut forged = command.clone();
            forged.args = Some("unexpected".into());
            assert!(!cached_command_current(&forged, &[forged.clone()]));
            forged = command.clone();
            forged.label.push('!');
            assert!(!cached_command_current(&forged, &[forged.clone()]));
        }
    }

    #[test]
    fn screenshot_membership_requires_search_and_no_pending_transition() {
        let enabled = HashSet::from(["screenshot".to_owned()]);
        let disabled = HashSet::from(["notes".to_owned()]);
        let capabilities = HashMap::from([("screenshot".to_owned(), Vec::new())]);
        assert!(membership_enabled(None, None, None, false));
        assert!(membership_enabled(Some(&enabled), None, None, false));
        assert!(!membership_enabled(Some(&disabled), None, None, false));
        assert!(!membership_enabled(Some(&enabled), Some(&capabilities), None, false));
        assert!(!membership_enabled(Some(&enabled), None, Some(PluginMembershipTarget::Screenshot), false));
        assert!(!membership_enabled(Some(&enabled), None, None, true));
        assert!(membership_enabled(Some(&enabled), None, Some(PluginMembershipTarget::Recording), false));
    }

    #[test]
    fn screenshot_membership_waits_for_independent_note_region_retirement() {
        let mut delayed = DelayedScreenshot::default();
        assert!(!delayed.is_busy());
        let note_region = delayed.begin_note_region().unwrap();
        assert!(delayed.is_busy());
        drop(note_region);
        assert!(!delayed.is_busy());
    }
}
