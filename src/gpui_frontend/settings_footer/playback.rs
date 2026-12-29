//! Keep the playback edit lease on the UI thread through final observer adoption.
use super::*;
use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcutInstallation;
use multi_launcher::settings::{
    OmniPreferencesSnapshot, PlaybackChordSnapshot, ScreenshotPreferencesSnapshot,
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
    use super::{SaveError, verified};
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
}
