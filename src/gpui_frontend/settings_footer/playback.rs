//! Keep the playback edit lease on the UI thread through final observer adoption.
use super::*;
use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcutInstallation;
use multi_launcher::settings::{
    MainRouteEdit, OmniPreferencesSnapshot, PlaybackChordSnapshot, ScreenshotPreferencesSnapshot,
};
use paste_sequences::runtime::SettingsPlaybackEdit;

type Reply = (
    Result<(MainAck, PlaybackChordSnapshot), SaveError>,
    Option<PlaybackShortcutInstallation>,
);

fn verified<T>(
    result: Result<(T, PlaybackChordSnapshot), SaveError>,
    expected: &PlaybackChordSnapshot,
    installed: bool,
) -> Result<T, SaveError> {
    let (preferences, saved) = result?;
    if !installed || &saved != expected {
        return Err(SaveError::CommittedUnverified(
            "The playback installation or saved shortcuts did not match the request.".into(),
        ));
    }
    Ok(preferences)
}

pub(super) struct Pending {
    root: Entity<RootWindow>,
    edit: SettingsPlaybackEdit,
    expected: PlaybackChordSnapshot,
    receiver: Receiver<Reply>,
}

/// An idle playback lease remains held until the combined listener transaction
/// has supplied an exact installation receipt.
pub(super) struct RouteLease {
    root: Entity<RootWindow>,
    edit: Option<SettingsPlaybackEdit>,
    expected: PlaybackChordSnapshot,
    previous: PlaybackShortcutInstallation,
}

impl Drop for RouteLease {
    fn drop(&mut self) {
        if let Some(edit) = &mut self.edit {
            // Abandoning the receiver leaves the installation unconfirmed.
            edit.lease.mark_uncertain();
        }
    }
}

fn confirmed_route_installation<'a>(
    expected: &PlaybackChordSnapshot,
    previous: &PlaybackShortcutInstallation,
    receipt: Option<(&PlaybackChordSnapshot, &PlaybackShortcutInstallation)>,
    failed: bool,
    reconciliation_required: bool,
    current: Option<&'a PlaybackShortcutInstallation>,
) -> Option<&'a PlaybackShortcutInstallation> {
    if reconciliation_required {
        return None;
    }
    let current = current?;
    if failed {
        // A confirmed rollback can advance the route generation.
        return (current.generation.observer == previous.generation.observer
            && current.generation.routes >= previous.generation.routes
            && current.routes == previous.routes)
            .then_some(current);
    }
    let (saved, installed) = receipt?;
    (saved == expected && installed == current).then_some(current)
}

impl RouteLease {
    pub(super) fn finish(
        mut self,
        result: &Result<multi_launcher::LauncherHotkeySaveAcknowledgement<MainRouteReceipt>, String>,
        reconciliation_required: bool,
        cx: &mut AsyncApp,
    ) -> Result<(), SaveError> {
        let receipt = result.as_ref().ok().and_then(|ack| {
            ack.snapshot.playback.as_ref().map(|(saved, installed)| (saved, installed))
        });
        let current = cx.update(|app| self.root.read(app).invocation.playback_installation().map(|(_, installed)| installed));
        let confirmed = confirmed_route_installation(
            &self.expected, &self.previous, receipt, result.is_err(), reconciliation_required, current.as_ref(),
        );
        let mut edit = self.edit.take().ok_or_else(|| SaveError::CommittedUnverified(
            "The playback edit lease was lost.".into(),
        ))?;
        if confirmed.is_none() {
            edit.lease.mark_uncertain();
        }
        let adopted = cx.update(|app| {
            self.root.update(app, |state, cx| state.finish_paste_settings_edit(edit, confirmed, cx))
        });
        if !adopted || confirmed.is_none() {
            return Err(SaveError::CommittedUnverified(
                "The combined playback and shortcut installation could not be confirmed.".into(),
            ));
        }
        Ok(())
    }
}

pub(super) fn begin_route(
    root: &Entity<RootWindow>,
    (before, expected): (PlaybackChordSnapshot, PlaybackChordSnapshot),
    changes: Vec<Change>,
    omni: Option<(OmniPreferencesSnapshot, OmniSearchSettings)>,
    screenshot: Option<(ScreenshotPreferencesSnapshot, ScreenshotPluginSettings)>,
    route: MainRouteEdit,
    cx: &mut App,
) -> Result<(Writer, SettingsBooleanSaveToken), String> {
    let previous = root.read(cx).invocation.playback_installation().map(|(_, installed)| installed)
        .ok_or("The playback shortcut observer is unavailable.")?;
    let lease = root.update(cx, |state, cx| state.reserve_paste_shortcut_edit_for(cx, None))
        .ok_or("Playback must be idle before saving playback and launcher shortcuts together.")?;
    let mut edit = SettingsPlaybackEdit { lease, paused_run: None };
    let authority = match edit.lease.combined_authority() {
        Ok(authority) => authority,
        Err(error) => {
            root.update(cx, |state, cx| state.finish_paste_settings_edit(edit, Some(&previous), cx));
            return Err(error);
        }
    };
    let wake = Arc::new(HashWakeSignal::default());
    let notify = wake.clone();
    let state = root.read(cx);
    let dispatched = state.settings_save_workers.begin_main_route_playback_save(
        state.settings_path.clone(), changes, omni, screenshot, route,
        (before, expected.clone()), authority, Arc::new(move || notify.notify()),
    );
    match dispatched {
        Ok(ticket) => {
            let token = ticket.token();
            Ok((Writer::Route {
                ticket,
                wake,
                playback: Some(RouteLease { root: root.clone(), edit: Some(edit), expected, previous }),
            }, token))
        }
        Err(error) => {
            root.update(cx, |state, cx| state.finish_paste_settings_edit(edit, Some(&previous), cx));
            Err(error)
        }
    }
}

pub(super) fn begin(
    root: &Entity<RootWindow>,
    (before, expected): (PlaybackChordSnapshot, PlaybackChordSnapshot),
    changes: Vec<Change>,
    omni: Option<(OmniPreferencesSnapshot, OmniSearchSettings)>,
    screenshot: Option<(ScreenshotPreferencesSnapshot, ScreenshotPluginSettings)>,
    cx: &mut App,
) -> Result<(Writer, SettingsBooleanSaveToken), String> {
    let edit = root
        .update(cx, |state, cx| state.reserve_paste_settings_edit(cx))
        .map_err(|_| "Playback is busy or changed. Check playback before retrying Save.")?;
    let paused = edit
        .paused_run
        .as_ref()
        .map(|(_, installation)| installation.clone());
    let state = root.read(cx);
    let owner = state.invocation.clone();
    let profile = state.app_data_root.clone();
    let path = state.settings_path.clone();
    let admission = state.restart_admission.clone();
    let replacement = expected.clone();
    let dispatched = state
        .settings_save_workers
        .begin_main_playback_save(move |token| {
            invocation_reconfigure::save_main_playback(
                &owner,
                &profile,
                &path,
                before,
                replacement,
                &admission,
                paused.as_ref(),
                &changes,
                omni.as_ref(),
                screenshot.as_ref(),
                token,
            )
        });
    match dispatched {
        Ok((receiver, token)) => Ok((
            Writer::Playback(Pending {
                root: root.clone(),
                edit,
                expected,
                receiver,
            }),
            token,
        )),
        Err(error) => {
            // No worker started. Resume a paused run only against its original installation.
            let prior = edit
                .paused_run
                .as_ref()
                .map(|(_, installed)| installed.clone());
            let resumed = root.update(cx, |state, cx| {
                state.finish_paste_settings_edit(edit, prior.as_ref(), cx)
            });
            if resumed {
                Err(error)
            } else {
                Err(format!(
                    "{error} The previous playback installation could not be confirmed."
                ))
            }
        }
    }
}

impl Pending {
    pub(super) async fn receive(self, cx: &mut AsyncApp) -> Result<Written, SaveError> {
        let Self {
            root,
            mut edit,
            expected,
            receiver,
        } = self;
        let (result, installation) = cx
            .background_executor()
            .spawn(async move {
                receiver.recv().unwrap_or_else(|_| {
                    (
                        Err(SaveError::CommittedUnverified(
                            "The playback writer ended without a receipt.".into(),
                        )),
                        None,
                    )
                })
            })
            .await;
        let result = verified(result, &expected, installation.is_some());
        if matches!(&result, Err(SaveError::CommittedUnverified(_))) {
            edit.lease.mark_uncertain();
        }
        let adopted = cx.update(|app| {
            root.update(app, |state, cx| {
                state.finish_paste_settings_edit(edit, installation.as_ref(), cx)
            })
        });
        if !adopted {
            return Err(SaveError::CommittedUnverified(
                "The effective playback shortcuts could not be confirmed.".into(),
            ));
        }
        Ok(Written {
            preferences: result?,
            route: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{SaveError, confirmed_route_installation, verified};
    use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::{
        PlaybackShortcut, PlaybackShortcutGeneration, PlaybackShortcutInstallation, PlaybackShortcutRoute,
    };
    use multi_launcher::settings::Settings;

    #[test]
    fn settings_footer_playback_requires_both_installation_and_exact_readback() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(
            &path,
            br#"{"paste_sequence":{"next_hotkey":null,"cancel_hotkey":null}}"#,
        )
        .unwrap();
        let before = Settings::playback_chord_snapshot(&path).unwrap();
        let expected = before.replacement([Some("Ctrl+F8".into()), None]).unwrap();
        assert!(matches!(
            verified(Ok(((), before)), &expected, true),
            Err(SaveError::CommittedUnverified(_))
        ));
        assert!(matches!(
            verified(Ok(((), expected.clone())), &expected, false),
            Err(SaveError::CommittedUnverified(_))
        ));
        assert!(verified(Ok(((), expected.clone())), &expected, true).is_ok());
        assert!(matches!(
            verified::<()>(Err(SaveError::Cancelled), &expected, false),
            Err(SaveError::Cancelled)
        ));
    }

    #[test]
    fn settings_footer_combined_route_requires_exact_playback_proof() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        std::fs::write(&path, br#"{"paste_sequence":{"next_hotkey":null,"cancel_hotkey":null}}"#).unwrap();
        let before = Settings::playback_chord_snapshot(&path).unwrap();
        let expected = before.replacement([Some("Ctrl+F8".into()), None]).unwrap();
        let previous = PlaybackShortcutInstallation {
            generation: PlaybackShortcutGeneration { observer: 3, routes: 4 },
            routes: Vec::new(),
        };
        let installed = PlaybackShortcutInstallation {
            generation: PlaybackShortcutGeneration { observer: 3, routes: 5 },
            routes: vec![PlaybackShortcutRoute {
                shortcut: PlaybackShortcut::Next,
                hotkey: super::super::super::parse_hotkey("Ctrl+F8").unwrap(),
            }],
        };
        macro_rules! verify {
            ($receipt:expr, $failed:expr, $uncertain:expr, $current:expr) => {
                confirmed_route_installation(&expected, &previous, $receipt, $failed, $uncertain, $current)
            };
        }
        assert_eq!(verify!(Some((&expected, &installed)), false, false, Some(&installed)), Some(&installed));
        assert!(verify!(Some((&before, &installed)), false, false, Some(&installed)).is_none());
        assert!(verify!(Some((&expected, &installed)), false, false, Some(&previous)).is_none());
        assert!(verify!(None, false, false, Some(&installed)).is_none());
        assert!(verify!(Some((&expected, &installed)), false, true, Some(&installed)).is_none());

        let restored = PlaybackShortcutInstallation {
            generation: PlaybackShortcutGeneration { observer: 3, routes: 6 },
            routes: previous.routes.clone(),
        };
        assert_eq!(verify!(None, true, false, Some(&restored)), Some(&restored));
        assert!(verify!(None, true, false, Some(&installed)).is_none());
        let different_observer = PlaybackShortcutInstallation {
            generation: PlaybackShortcutGeneration { observer: 7, routes: 6 },
            routes: previous.routes.clone(),
        };
        assert!(verify!(None, true, false, Some(&different_observer)).is_none());
        assert!(verify!(None, true, true, Some(&restored)).is_none());
    }
}
