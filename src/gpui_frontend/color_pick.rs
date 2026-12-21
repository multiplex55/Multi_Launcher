//! GPUI presentation of the shared frozen screen color picker.

use super::*;
use multi_launcher::color_pick::{
    ColorPickController, ColorPickEvent, ColorPickOutcome, ColorPickSessionId,
};
use multi_launcher::launcher_parking::LauncherParkingTransaction;
use multi_launcher::mkmacro::screen::ScreenRect;
use multi_launcher::plugins::color_picker::ColorPickerPlugin;
use std::time::{Duration, Instant};

pub(super) const WAIT: &str =
    "Wait for the screen color picker to finish, or press Escape to cancel it.";

pub(super) fn current_provider(
    plugin: &ColorPickerPlugin,
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    search_providers::search_routed(
        [plugin as &dyn multi_launcher::plugin::Plugin],
        query,
        enabled,
        capabilities,
    )
    .iter()
    .any(|(provider, published)| provider == "color_picker" && published == action)
}

#[derive(Default)]
pub(super) struct ColorPick {
    controller: ColorPickController,
    session: Option<Session>,
}

struct Session {
    id: ColorPickSessionId,
    root: NativeWindow,
    revision: u64,
    query: String,
    search_epoch: u64,
    parking: Option<LauncherParkingTransaction<ColorPickSessionId>>,
    parked_foreground: Option<ForegroundIdentity>,
    parking_verified: bool,
    superseded: bool,
    pending: Option<ColorPickOutcome>,
    restore_error: Option<String>,
    _permit: EffectPermit,
}

impl ColorPick {
    pub(super) fn is_busy(&self) -> bool {
        self.session.is_some()
    }

    pub(super) fn cancel(&mut self) {
        if let Some(session) = &mut self.session {
            session.superseded = true;
        }
        self.controller.cancel();
    }
}

impl Session {
    fn park(&mut self, desktop: ScreenRect) -> Result<(), String> {
        if current_foreground_identity() != Some(self.root.identity)
            || !native_window_is_visible(self.root)?
        {
            return Err("The launcher lost foreground before screen color picking".into());
        }
        self.parking = Some(LauncherParkingTransaction::begin(
            self.id,
            self.root.identity.hwnd,
            desktop,
        )?);
        set_native_window_visible(self.root, false)?;
        self.parked_foreground = current_foreground_identity();
        Ok(())
    }

    fn verify_parking(&self) -> Result<bool, String> {
        let parking = self
            .parking
            .as_ref()
            .ok_or_else(|| "Color picker lost its launcher parking transaction".to_owned())?;
        Ok(!native_window_is_visible(self.root)? && parking.verify()?)
    }

    fn restore(&mut self, visibility: &RootVisibility) -> Result<(), String> {
        let Some(parking) = &mut self.parking else {
            return Ok(());
        };
        if !native_window_is_valid(self.root) {
            parking.commit_hidden();
            self.superseded = true;
            return Ok(());
        }
        if !visibility.is_current(self.revision, true) {
            self.superseded = true;
            return parking.restore_if_still_parked();
        }
        parking.restore()?;
        if visibility.is_current(self.revision, true) {
            set_native_window_visible(self.root, true)?;
        } else {
            self.superseded = true;
        }
        Ok(())
    }
}

fn picked_query(outcome: ColorPickOutcome, current: bool) -> Result<Option<String>, String> {
    if !current {
        return Ok(None);
    }
    match outcome {
        ColorPickOutcome::Picked(color) => Ok(Some(format!("color {}", color.hex()))),
        ColorPickOutcome::Cancelled => Ok(None),
        ColorPickOutcome::Failed(error) => Err(error),
    }
}

impl RootWindow {
    pub(super) fn begin_color_pick(
        &mut self,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.color_pick.is_busy() {
            return Ok(());
        }
        if self.coordinate_commands.is_busy() { return Err(super::coordinate_commands::WAIT.into()); }
        self.recording.admit_capture()?;
        if self.ocr_session.is_some() {
            return Err(ocr_selection::WAIT.into());
        }
        if self.screenshot_countdown.is_busy()
            || self.image_crop_screenshot.is_some()
            || multi_launcher::hotkey::launcher_invocation::exclusive_owners() != 0
        {
            return Err(
                "Finish the current screen capture or macro operation before picking a color."
                    .into(),
            );
        }
        let native = self
            .native_window
            .filter(|native| {
                self.root_window
                    .is_some_and(|root| root.window_id() == window.window_handle().window_id())
                    && current_foreground_identity() == Some(native.identity)
                    && self.floating_workspace_host_is_current()
            })
            .ok_or_else(|| "Activate the launcher before picking a screen color.".to_owned())?;
        if window.has_active_dialog(cx) {
            return Err("Finish the current launcher dialog before picking a screen color.".into());
        }
        let revision = self
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let Some(id) = self.color_pick.controller.request(Instant::now())? else {
            return Ok(());
        };
        self.color_pick.session = Some(Session {
            id,
            root: native,
            revision,
            query: self.query.read(cx).value().to_string(),
            search_epoch: self.search_command_epoch,
            parking: None,
            parked_foreground: None,
            parking_verified: false,
            superseded: false,
            pending: None,
            restore_error: None,
            _permit: permit,
        });
        cx.spawn_in(window, async move |root, cx| {
            loop {
                let next = root
                    .update_in(cx, |root, window, cx| root.poll_color_pick(id, window, cx))
                    .ok()
                    .flatten();
                let Some(next) = next else {
                    break;
                };
                cx.background_executor().timer(next).await;
            }
        })
        .detach();
        Ok(())
    }

    fn poll_color_pick(
        &mut self,
        id: ColorPickSessionId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Duration> {
        let color_pick = &mut self.color_pick;
        let session = color_pick
            .session
            .as_mut()
            .filter(|session| session.id == id)?;
        if self.native_window != Some(session.root)
            || !native_window_is_valid(session.root)
            || !self.root_visibility.is_current(session.revision, true)
            || self.restart_admission.is_fenced()
            || self.search_command_epoch != session.search_epoch
            || self.query.read(cx).value().as_str() != session.query
            || multi_launcher::hotkey::launcher_invocation::exclusive_owners() != 0
        {
            session.superseded = true;
            color_pick.controller.cancel();
        } else if session.parking_verified
            && session.pending.is_none()
            && !session.verify_parking().unwrap_or(false)
        {
            color_pick.controller.cancel();
            session.pending = Some(ColorPickOutcome::Failed(
                "Launcher moved or became visible during screen color picking.".into(),
            ));
        }

        let now = Instant::now();
        for event in color_pick.controller.poll(now) {
            match event {
                ColorPickEvent::ParkLauncher {
                    session: event_id,
                    desktop,
                } if event_id == id => {
                    let result = session.park(desktop);
                    color_pick.controller.parking_applied(id, result);
                }
                ColorPickEvent::VerifyParking { session: event_id } if event_id == id => {
                    let result = session.verify_parking();
                    session.parking_verified = matches!(result, Ok(true));
                    color_pick.controller.parking_verified(id, result, now);
                }
                ColorPickEvent::Finished {
                    session: event_id,
                    outcome,
                } if event_id == id => {
                    session.pending.get_or_insert(outcome);
                }
                _ => {}
            }
        }
        if color_pick.controller.is_active()
            || color_pick.controller.capture_cleanup_pending()
            || session.pending.is_none()
        {
            return Some(Duration::from_millis(25));
        }
        if let Err(error) = session.restore(&self.root_visibility) {
            if session.restore_error.as_ref() != Some(&error) {
                self.launcher_search_error = Some(format!(
                    "Could not restore launcher after color picking: {error}"
                ));
                session.restore_error = Some(error);
                cx.notify();
            }
            return Some(Duration::from_millis(250));
        }
        let mut session = color_pick.session.take()?;
        if self.restart_status.as_deref() == Some(WAIT) {
            self.restart_status = None;
        }
        if session.restore_error.as_ref().is_some_and(|error| {
            self.launcher_search_error.as_deref()
                == Some(format!("Could not restore launcher after color picking: {error}").as_str())
        }) {
            self.launcher_search_error = None;
        }
        let foreground = current_foreground_identity();
        let focus_is_current =
            foreground == Some(session.root.identity) || foreground == session.parked_foreground;
        let current =
            !session.superseded && self.root_visibility.is_current(session.revision, true);
        let outcome = session
            .pending
            .take()
            .unwrap_or(ColorPickOutcome::Cancelled);
        match picked_query(outcome, current && focus_is_current) {
            Ok(Some(query)) => {
                self.query_history.reset();
                self.search_completion.clear_for_query_replacement();
                self.launcher_search_error = None;
                self.query
                    .update(cx, |state, cx| state.replace_all(query, window, cx));
            }
            Ok(None) => {}
            Err(error) => self.launcher_search_error = Some(error),
        }
        if current
            && focus_is_current
            && session.parking.is_some()
            && (foreground == Some(session.root.identity)
                || activate_native_window(session.root).is_ok())
        {
            self.query.focus_handle(cx).focus(window, cx);
        }
        cx.notify();
        None
    }
}

#[cfg(test)]
mod tests {
    use super::super::settings_color_picker::apply_provider_color;
    use super::{
        ActivationSource, ColorPickOutcome, Command, HashMap, HashSet, InstalledLauncherProviders,
        InstalledSearchRoute, current_provider, parse_action, parse_installed_search_invocation,
        picked_query, search_providers,
    };
    use multi_launcher::{color::RgbColor, plugin::Plugin};

    #[test]
    fn installed_color_picker_routes_pick_and_publishes_configured_formats() {
        let mut providers = InstalledLauncherProviders::test_without_persisted_providers();
        providers
            .color_picker
            .apply_settings(&serde_json::json!({ "color": [40, 80, 120, 255] }));
        let enabled = HashSet::from(["color_picker".to_owned()]);
        let search = |query| {
            search_providers::search_routed(providers.plugins(), query, Some(&enabled), None)
        };
        let pk = search("color pick");
        let [(provider, action)] = pk.as_slice() else {
            panic!("expected installed screen picker");
        };
        assert_eq!(provider, "color_picker");
        assert_eq!(
            parse_installed_search_invocation(action.clone(), ActivationSource::Enter)
                .unwrap()
                .route,
            InstalledSearchRoute::ColorPick
        );
        let expected =
            multi_launcher::plugins::color_picker::color_actions(RgbColor::new(40, 80, 120));
        for query in ["color", "color #285078"] {
            let rows = search(query);
            assert_eq!(
                rows.iter().map(|(_, action)| action).collect::<Vec<_>>(),
                expected.iter().collect::<Vec<_>>()
            );
            for (_, row) in &rows {
                assert!(current_provider(
                    &providers.color_picker,
                    query,
                    row,
                    Some(&enabled),
                    None
                ));
                assert!(!current_provider(
                    &providers.color_picker,
                    "color pick",
                    row,
                    Some(&enabled),
                    None
                ));
                assert!(matches!(
                    parse_action(row),
                    Ok(Command::Clipboard(
                        multi_launcher::commands::ClipboardCommand::SetText { .. }
                    ))
                ));
            }
        }
        let denied = HashMap::from([("color_picker".to_owned(), Vec::new())]);
        assert!(
            search_providers::search_routed(
                providers.plugins(),
                "color pick",
                Some(&enabled),
                Some(&denied)
            )
            .is_empty()
        );
    }

    #[test]
    fn settings_color_change_updates_the_installed_provider_for_bare_color_queries() {
        let mut providers = InstalledLauncherProviders::test_without_persisted_providers();
        let rgba = [40, 80, 120, 128];
        apply_provider_color(&mut providers.color_picker, rgba);

        let mut stock_provider =
            multi_launcher::plugins::color_picker::ColorPickerPlugin::default();
        stock_provider.apply_settings(&serde_json::json!({ "color": rgba }));
        assert_eq!(
            providers.color_picker.default_settings(),
            stock_provider.default_settings(),
            "the GPUI settings path must preserve the stock provider's one-pass sRGBA conversion"
        );

        let enabled = HashSet::from(["color_picker".to_owned()]);
        let rows =
            search_providers::search_routed(providers.plugins(), "color", Some(&enabled), None);
        assert_eq!(rows.len(), 3, "expected all three bare-color results");
        assert!(rows.iter().all(|(provider, _)| provider == "color_picker"));
        let expected = stock_provider.search("color");
        assert_eq!(
            rows.iter().map(|(_, action)| action).collect::<Vec<_>>(),
            expected.iter().collect::<Vec<_>>(),
            "the bare color route must publish the same effective RGB as the installed stock provider"
        );
    }

    #[test]
    fn only_current_picked_color_replaces_the_search_query() {
        let picked = ColorPickOutcome::Picked(RgbColor::new(40, 80, 120));
        assert_eq!(
            picked_query(picked.clone(), true).unwrap().as_deref(),
            Some("color #285078")
        );
        assert_eq!(picked_query(picked, false).unwrap(), None);
        assert_eq!(
            picked_query(ColorPickOutcome::Cancelled, true).unwrap(),
            None
        );
        assert!(picked_query(ColorPickOutcome::Failed("fixture failure".into()), true).is_err());
    }
}
