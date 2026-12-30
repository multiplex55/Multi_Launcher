//! Settled-turn GPUI adapter for the stock typed hotkey transaction.
use super::*;
use multi_launcher::hotkey::reconfiguration::{
    AppliedHotkeyReconfiguration, HotkeyReconfigurationError as Error, HotkeyReconfigurationId,
    HotkeyRuntimeGeneration, HotkeyRuntimeMessage, PlaybackPreparation, PreparedHotkeyReconfiguration,
};
use multi_launcher::settings::{
    JumpPreferences, MainPreferencesAcknowledgement, OmniPreferencesSnapshot, PlaybackChordSnapshot,
    PreparedMainPlayback, ScopedSettingChange, ScopedSettingsError, ScreenshotPreferencesSnapshot,
    Settings, SettingsBooleanSaveToken,
};
use multi_launcher::plugins::{omni_search::OmniSearchSettings, screenshot::ScreenshotPluginSettings};
use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::{
    PlaybackShortcutInstallation, PlaybackShortcutReducer, PlaybackShortcutReplacementError, PlaybackShortcutRoute,
};
use multi_launcher::paste_sequence::{
    HotkeyChord, SequenceDraft, SequenceHotkeyBinding, SequenceId, SequenceSnapshot, SequenceStore,
    PASTE_SEQUENCES_FILE,
};
use multi_launcher::paste_sequence::admission::{ObservedPastePolicy, PhysicalPasteAvailability, PhysicalPastePolicy, physical_paste_bridge};

fn exact_launcher_leaf(
    prepared: &Option<String>,
    requested: &Option<String>,
    current: &Option<String>,
) -> bool {
    prepared == requested && prepared == current
}

fn launcher_only_candidate(current: &Settings, candidate: &Settings) -> bool {
    same_other_routes(current, candidate)
        && JumpPreferences::from_settings(current) == JumpPreferences::from_settings(candidate)
}

fn jump_only_candidate(current: &Settings, candidate: &Settings) -> bool {
    same_other_routes(current, candidate) && current.hotkey == candidate.hotkey
}

fn playback_values(settings: &Settings) -> PlaybackChords {
    [settings.paste_sequence.next_hotkey.clone(), settings.paste_sequence.cancel_hotkey.clone()]
}

fn normalize_playback_edit(
    current: &Settings, candidate: &Settings, before: &PlaybackChords, after: &PlaybackChords,
) -> Result<Settings, Error> {
    if before == after || &playback_values(current) != before || &playback_values(candidate) != after {
        return Err(Error::StaleGeneration);
    }
    let mut normalized = candidate.clone();
    normalized.paste_sequence.next_hotkey.clone_from(&before[0]);
    normalized.paste_sequence.cancel_hotkey.clone_from(&before[1]);
    Ok(normalized)
}

fn mixed_route_candidate(
    current: &Settings,
    candidate: &Settings,
    baseline: &multi_launcher::settings::ShortcutEditSnapshot,
) -> bool {
    use multi_launcher::settings::ShortcutEditSnapshot;
    if JumpPreferences::from_settings(current) == JumpPreferences::from_settings(candidate) {
        return false;
    }
    // Remove only the authorized change. The normal Jump boundary must still
    // reject every other shortcut, playback, radial or Screen Draw mutation.
    let mut normalized = candidate.clone();
    match baseline {
        ShortcutEditSnapshot::Launcher(before) => {
            if current.hotkey != before.value || candidate.hotkey == before.value {
                return false;
            }
            normalized.hotkey.clone_from(&before.value);
        }
        ShortcutEditSnapshot::Stock(before) => {
            if before.shortcut.value(current) != &before.value
                || before.shortcut.value(candidate) == &before.value
            {
                return false;
            }
            before.shortcut.apply(&mut normalized, before.value.clone());
        }
    }
    jump_only_candidate(current, &normalized)
}

fn shortcut_only_candidate(current: &Settings, candidate: &Settings) -> bool {
    if launcher_only_candidate(current, candidate) { return true; }
    use multi_launcher::settings::StockShortcut;
    if current.hotkey != candidate.hotkey || JumpPreferences::from_settings(current) != JumpPreferences::from_settings(candidate) {
        return false;
    }
    let shortcuts = [StockShortcut::Quit, StockShortcut::QuickHelp, StockShortcut::RecordingStop];
    let changed: Vec<_> = shortcuts.into_iter()
        .filter(|shortcut| shortcut.value(current) != shortcut.value(candidate)).collect();
    if changed.len() != 1 { return false; }
    let mut normalized = candidate.clone();
    changed[0].apply(&mut normalized, changed[0].value(current).clone());
    launcher_only_candidate(current, &normalized)
}

fn stock_playback_conflict(owner: &invocation::Owner, settings: &Settings) -> bool {
    [
        settings.quit_hotkey(),
        settings.help_hotkey(),
        settings.recording_stop_hotkey.as_deref().and_then(parse_hotkey),
    ].into_iter().flatten().any(|hotkey| owner.playback_route_conflicts(hotkey))
}

fn launcher_changes_active_help(jump_edit: bool, active: Option<Hotkey>, proposed: Option<Hotkey>) -> bool {
    !jump_edit && active.is_some() && proposed != active
}

fn same_other_routes(current: &Settings, candidate: &Settings) -> bool {
    current.quit_hotkey == candidate.quit_hotkey
        && current.help_hotkey == candidate.help_hotkey
        && current.recording_stop_hotkey == candidate.recording_stop_hotkey
        && current.paste_sequence.next_hotkey == candidate.paste_sequence.next_hotkey
        && current.paste_sequence.cancel_hotkey == candidate.paste_sequence.cancel_hotkey
        && current
            .enabled_plugins
            .as_ref()
            .is_none_or(|plugins| plugins.contains("paste_sequence"))
            == candidate
                .enabled_plugins
                .as_ref()
                .is_none_or(|plugins| plugins.contains("paste_sequence"))
        && current.plugin_settings.get("screen_draw")
            == candidate.plugin_settings.get("screen_draw")
        && serde_json::to_value(&current.radial).ok()
            == serde_json::to_value(&candidate.radial).ok()
}

struct Prepared {
    _directory_pending: DirectoryPending,
    id: HotkeyReconfigurationId,
    generation: u64,
    base_revision: u64,
    fingerprint: RouteDependencies,
    launcher: Hotkey,
    hotkey_value: Option<String>,
    help: QuickHelpShortcutAdmission,
    candidate: Option<invocation::Installed>,
    fallback: Option<invocation::Installed>,
    stock_handoff: StockHandoff,
    playback: Option<PreparedPlayback>,
}

struct PreparedPlayback {
    edit: PlaybackPreparation,
    previous: PlaybackShortcutInstallation,
    desired: Vec<PlaybackShortcutRoute>,
}

impl PreparedPlayback {
    fn current(&self, owner: &invocation::Owner, settings: &Settings) -> bool {
        owner.owns_combined_playback_edit(self.edit.authority())
            && &playback_values(settings) == self.edit.after()
            && owner.playback_installation().is_some_and(|(_, installed)| installed == self.previous)
    }

    fn adopt_reload(&mut self, owner: &invocation::Owner) -> bool {
        owner.owns_combined_playback_edit(self.edit.authority())
            && owner.playback_installation().is_some_and(|(_, installed)| {
                adopt_unchanged_reload(&mut self.previous, installed)
            })
    }
}

// SettingsReload drains the hook and re-installs the same playback routes
// before acknowledging either the forward or compensating stock handoff.
fn adopt_unchanged_reload(previous: &mut PlaybackShortcutInstallation, installed: PlaybackShortcutInstallation) -> bool {
    if installed.generation.observer != previous.generation.observer
        || previous.generation.routes.checked_add(1) != Some(installed.generation.routes)
        || installed.routes != previous.routes
    {
        return false;
    }
    *previous = installed;
    true
}

enum StockHandoff {
    None,
    Applying {
        receipt: multi_launcher::hotkey::launcher_invocation::RouteHandoff,
        previous: invocation::ObserverRoutes,
        next: invocation::ObserverRoutes,
    },
    Installed(invocation::ObserverRoutes),
    Restoring {
        receipt: multi_launcher::hotkey::launcher_invocation::RouteHandoff,
        previous: invocation::ObserverRoutes,
        failure: String,
        certain: bool,
    },
}

struct DirectoryPending {
    owner: Arc<invocation::Owner>,
    generation: u64,
    wake: Sender<()>,
}

impl Drop for DirectoryPending {
    fn drop(&mut self) {
        self.owner.clear_directory_pending(self.generation);
        let _ = self.wake.send(());
    }
}

#[derive(Clone, Debug, PartialEq)]
struct RouteDependencies {
    stock: crate::HotkeyRouteDependencies,
    jump: JumpPreferences,
}

fn saved_bindings(root: &std::path::Path, settings: &Settings) -> Result<Vec<SequenceHotkeyBinding>, Error> {
    if settings.enabled_plugins.as_ref().is_some_and(|plugins| !plugins.contains("paste_sequence")) {
        return Ok(Vec::new());
    }
    SequenceStore::new(root.join(PASTE_SEQUENCES_FILE))
        .load()
        .map(|snapshot| snapshot.hotkey_bindings())
        .map_err(|error| Error::Validation(error.to_string()))
}

pub(super) fn read_route_reservations(
    root: &multi_launcher::platform::app_data::AppDataRoot, settings: &Settings,
) -> Result<(multi_launcher::hotkey::validation::ValidatedHotkeyRoutes, Vec<crate::PasteSequenceHotkeyRoute>, Vec<crate::PasteSequenceRouteOmission>), Error> {
    let bindings = saved_bindings(root.path(), settings)?;
    read_route_reservations_with_bindings(root, settings, &bindings)
}

pub(super) fn radial_settings_reserved_hotkeys(
    root: &multi_launcher::platform::app_data::AppDataRoot,
    settings: &Settings,
) -> Result<Vec<(String, String)>, String> {
    // Resolve other owners without admitting radial routes against themselves.
    // The radial validator reports their conflicts against these reservations.
    let mut other_routes = settings.clone();
    other_routes.radial.enabled = false;
    let (_, sequences, _) = read_route_reservations(root, &other_routes)
        .map_err(|error| error.to_string())?;
    Ok(crate::reserved_launcher_hotkeys_with_sequences(settings, &sequences))
}

fn read_route_reservations_with_bindings(
    root: &multi_launcher::platform::app_data::AppDataRoot, settings: &Settings, bindings: &[SequenceHotkeyBinding],
) -> Result<(multi_launcher::hotkey::validation::ValidatedHotkeyRoutes, Vec<crate::PasteSequenceHotkeyRoute>, Vec<crate::PasteSequenceRouteOmission>), Error> {
    let radial = read_radial_reservations(root, settings)?;
    validate_route_reservations(root, settings, &radial, bindings)
}

pub(super) fn validate_route_reservations(
    root: &multi_launcher::platform::app_data::AppDataRoot, settings: &Settings,
    radial: &crate::RadialDocument, bindings: &[SequenceHotkeyBinding],
) -> Result<(multi_launcher::hotkey::validation::ValidatedHotkeyRoutes, Vec<crate::PasteSequenceHotkeyRoute>, Vec<crate::PasteSequenceRouteOmission>), Error> {
    let mut effective = settings.clone();
    let help = admit_quick_help_shortcut(settings.help_hotkey.as_deref(), settings.hotkey(),
        settings.experimental_jump_mode_enabled, settings.jump_mode_activation_chord);
    if help.shortcut.is_none() {
        effective.help_hotkey = None;
    }
    let settings = &effective;
    let macros = multi_launcher::mkmacro::read_hotkey_reservation_document(root.path())
        .map_err(|error| Error::Validation(error.to_string()))?;
    crate::resolve_hotkey_route_reservations(settings, radial, macros.as_ref(), Some(bindings))
}

pub(super) fn document_route_reservations(
    root: &multi_launcher::platform::app_data::AppDataRoot,
    settings: &Settings,
    document: &crate::RadialDocument,
) -> Result<Vec<crate::PasteSequenceHotkeyRoute>, String> {
    let bindings = saved_bindings(root.path(), settings).map_err(|error| error.to_string())?;
    validate_route_reservations(root, settings, document, &bindings)
        .map(|(_, routes, _)| routes).map_err(|error| error.to_string())
}

fn read_radial_reservations(
    root: &multi_launcher::platform::app_data::AppDataRoot,
    settings: &Settings,
) -> Result<Arc<crate::RadialDocument>, Error> {
    use multi_launcher::radial::store::{CandidateState, RadialStore, StoreError};
    let store = RadialStore::new(root).map_err(|error| Error::Validation(error.to_string()))?;
    let radial = if settings.radial.enabled {
        match store.reload() {
            Ok(document) => document,
            Err(StoreError::Candidate(CandidateState::Missing | CandidateState::Empty)) => store.snapshot()
                .map_err(|error| Error::Validation(error.to_string()))?,
            Err(error) => return Err(Error::Validation(error.to_string())),
        }
    } else {
        store.snapshot().map_err(|error| Error::Validation(error.to_string()))?
    };
    Ok(radial)
}

/// Run off the UI and polling threads. Recorder controls are reserved by the
/// macro validator against macro triggers, but are not launcher registrations.
pub(super) fn check_recorder_shortcut(
    root: &multi_launcher::platform::app_data::AppDataRoot,
    path: &str,
    document: &multi_launcher::mkmacro::MkMacroDocument,
    action: multi_launcher::mkmacro::recorder_hotkeys::RecorderControlAction,
) -> Result<(), String> {
    Settings::with_current(path, |settings, _| {
        let bindings = saved_bindings(root.path(), settings).map_err(|error| error.to_string())?;
        let radial = read_radial_reservations(root, settings).map_err(|error| error.to_string())?;
        let (_, routes, _) = crate::resolve_hotkey_route_reservations(
            settings, &radial, Some(document), Some(&bindings),
        ).map_err(|error| error.to_string())?;
        let mut reserved = crate::reserved_launcher_hotkeys_with_sequences(settings, &routes);
        if settings.radial.enabled {
            reserved.extend(crate::radial_global_hotkey_reservations(settings, &radial));
        }
        use multi_launcher::mkmacro::recorder_hotkeys::RecorderControlAction::*;
        let key = match action {
            Toggle => Some(&document.settings.record_toggle_hotkey),
            PauseResume => document.settings.recorder.pause_resume_hotkey.as_ref(),
            Marker => document.settings.recorder.marker_hotkey.as_ref(),
        }.ok_or_else(|| "The recorder binding was removed.".to_owned())?;
        check_recorder_reservations(settings, key, &reserved)
    })
}

fn check_recorder_reservations(
    settings: &Settings,
    key: &multi_launcher::mkmacro::MkHotkey,
    reserved: &[(String, String)],
) -> Result<(), String> {
    let chord = multi_launcher::mkmacro::hotkeys::canonical_hotkey(key);
    let Some(trigger) = parse_hotkey(&chord.replace("META+", "WIN+").replace(' ', "")) else {
        // The recorder supports keys outside the launcher's trigger vocabulary.
        return Ok(());
    };
    if let Some((owner, _)) = reserved.iter().find(|(_, other)| {
        parse_hotkey(other).is_some_and(|other| crate::hotkeys_can_cofire(trigger, other))
    }) {
        return Err(format!("This shortcut can also activate {owner}."));
    }
    if settings.experimental_jump_mode_enabled
        && let Some(conflict) = multi_launcher::hotkey::validation::jump_chord_conflict(
            settings.jump_mode_activation_chord, [("MkMacro recorder", trigger)],
        )
    {
        return Err(conflict);
    }
    Ok(())
}

pub(super) fn startup_sequences(
    root: &multi_launcher::platform::app_data::AppDataRoot, settings: &Settings,
    document: &crate::RadialDocument, radial_usable: bool,
) -> Result<Vec<crate::PasteSequenceHotkeyRoute>, Error> {
    if settings.radial.enabled && !radial_usable {
        return Err(Error::Validation("The radial document could not be validated.".into()));
    }
    if !settings.radial.enabled && !crate::paste_sequence_enabled(settings) {
        return Ok(Vec::new());
    }
    let bindings = saved_bindings(root.path(), settings)?;
    let (_, routes, _) = validate_route_reservations(root, settings, document, &bindings)?;
    Ok(routes)
}

#[cfg(test)]
fn startup_playback_candidates(
    root: &multi_launcher::platform::app_data::AppDataRoot, settings: &Settings,
) -> Result<Vec<invocation::PlaybackShortcutRoute>, Error> {
    if settings.enabled_plugins.as_ref().is_some_and(|plugins| !plugins.contains("paste_sequence"))
    { return Ok(Vec::new()); }
    let routes = startup_sequences(root, settings, &crate::RadialDocument::starter(), true)?;
    Ok(supported_playback_routes(&routes, settings))
}

pub(super) fn supported_playback_routes(routes: &[crate::PasteSequenceHotkeyRoute], settings: &Settings) -> Vec<invocation::PlaybackShortcutRoute> {
    use crate::PasteSequenceHotkeyAction::{Cancel, Next, Start};
    let physical_paste = parse_hotkey("Ctrl+V");
    routes.iter().filter_map(|route| {
        let shortcut = match route.action {
            Next => invocation::PlaybackShortcut::Next,
            Cancel => invocation::PlaybackShortcut::Cancel,
            Start(id) => invocation::PlaybackShortcut::Start(id),
        };
        let hotkey = route.hotkey;
        (multi_launcher::hotkey::launcher_invocation::vk_from_key(hotkey.key).is_some()
            && physical_paste.is_some_and(|paste| !crate::hotkeys_can_cofire(hotkey, paste))
            && !(settings.experimental_jump_mode_enabled && jump_chord_conflict(
                settings.jump_mode_activation_chord, [("Paste Sequence shortcut", hotkey)],
            ).is_some())
            && !GPUI_BOUND_KEYS.iter().any(|binding| {
                parse_gpui_bound_chord(binding.chord).is_some_and(|local| polling_hotkey_can_cofire_with_exact_binding(hotkey, local))
            })).then_some((shortcut, hotkey))
    }).collect()
}

type PlaybackChords = [Option<String>; 2];

#[derive(Debug)]
pub(super) struct PlaybackChordEditError {
    pub(super) message: String,
    pub(super) uncertain: bool,
}

impl PlaybackChordEditError {
    fn refused(message: impl ToString) -> Self { Self { message: message.to_string(), uncertain: false } }
    pub(super) fn uncertain(message: impl ToString) -> Self {
        Self { message: format!("{} Restart to reconcile Playback Settings.", message.to_string()), uncertain: true }
    }
}

enum PlaybackReplacement {
    Applied(PlaybackShortcutInstallation),
    NotApplied(String),
    Unknown(String),
}

fn validated_playback_edit(
    root: &multi_launcher::platform::app_data::AppDataRoot, settings: &Settings,
    active: (u64, Hotkey, Option<Hotkey>),
    installed: &PlaybackShortcutInstallation,
) -> anyhow::Result<Vec<PlaybackShortcutRoute>> {
    let (base, routes, _) = read_route_reservations(root, settings).map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let help = admit_quick_help_shortcut(settings.help_hotkey.as_deref(), base.launcher,
        settings.experimental_jump_mode_enabled, settings.jump_mode_activation_chord).shortcut.map(|help| help.hotkey);
    anyhow::ensure!(base.launcher == active.1 && help == active.2, "Launcher or Quick Help reservations changed.");
    validated_playback_routes(&routes, settings, installed)
}

fn validated_playback_routes(
    routes: &[crate::PasteSequenceHotkeyRoute], settings: &Settings,
    installed: &PlaybackShortcutInstallation,
) -> anyhow::Result<Vec<PlaybackShortcutRoute>> {
    let prepared = supported_playback_routes(routes, settings).into_iter()
        .map(|(shortcut, hotkey)| PlaybackShortcutRoute { shortcut, hotkey })
        .filter(|route| !matches!(route.shortcut, invocation::PlaybackShortcut::Start(_))
            || installed.routes.contains(route))
        .collect::<Vec<_>>();
    for (shortcut, configured) in [
        (invocation::PlaybackShortcut::Next, &settings.paste_sequence.next_hotkey),
        (invocation::PlaybackShortcut::Cancel, &settings.paste_sequence.cancel_hotkey),
    ] {
        if let Some(chord) = configured {
            let expected = parse_hotkey(chord).ok_or_else(|| anyhow::anyhow!("Enter a valid {shortcut:?} shortcut."))?;
            anyhow::ensure!(prepared.iter().any(|route| route.shortcut == shortcut && route.hotkey == expected),
                "The {shortcut:?} shortcut conflicts with a reservation or cannot be installed.");
        }
    }
    PlaybackShortcutReducer::new(prepared.clone(), |_| false).map_err(|error| anyhow::anyhow!("{error:?}"))?;
    Ok(prepared)
}

fn replace_playback_installation(
    owner: &invocation::Owner,
    expected: &PlaybackShortcutInstallation,
    routes: &[PlaybackShortcutRoute],
) -> PlaybackReplacement {
    let mut ticket = match owner.begin_playback_edit_replacement(expected, routes.to_vec()) {
        Ok(ticket) => ticket,
        Err(PlaybackShortcutReplacementError::Rejected { installed, reason }) if installed == *expected => {
            return PlaybackReplacement::NotApplied(reason);
        }
        Err(error) => return PlaybackReplacement::Unknown(format!("Playback shortcut installation could not be confirmed: {error:?}")),
    };
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while std::time::Instant::now() < deadline {
        if let Some(result) = ticket.try_complete() {
            return match result {
                Ok(receipt) if receipt.request == ticket.request() && receipt.previous == *expected
                    && receipt.installed.generation.observer == expected.generation.observer
                    && expected.generation.routes.checked_add(1) == Some(receipt.installed.generation.routes)
                    && receipt.installed.routes == routes
                    && owner.playback_installation().is_some_and(|(_, installed)| installed == receipt.installed) =>
                    PlaybackReplacement::Applied(receipt.installed),
                _ => PlaybackReplacement::Unknown("Playback shortcut installation could not be confirmed.".into()),
            };
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    PlaybackReplacement::Unknown("The playback shortcut acknowledgement timed out.".into())
}

fn saved_start_routes(
    root: &multi_launcher::platform::app_data::AppDataRoot, settings: &Settings,
    active: (u64, Hotkey, Option<Hotkey>), previous: &PlaybackShortcutInstallation,
    snapshot: &SequenceSnapshot,
    id: SequenceId,
) -> anyhow::Result<Vec<PlaybackShortcutRoute>> {
    anyhow::ensure!(settings.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("paste_sequence")),
        "Paste Sequences is disabled.");
    let (base, routes, _) = read_route_reservations_with_bindings(root, settings, &snapshot.hotkey_bindings())
        .map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let help = admit_quick_help_shortcut(settings.help_hotkey.as_deref(), base.launcher,
        settings.experimental_jump_mode_enabled, settings.jump_mode_activation_chord).shortcut.map(|help| help.hotkey);
    anyhow::ensure!(base.launcher == active.1 && help == active.2, "Launcher or Quick Help reservations changed.");
    let supported = supported_playback_routes(&routes, settings).into_iter()
        .map(|(shortcut, hotkey)| PlaybackShortcutRoute { shortcut, hotkey }).collect::<Vec<_>>();
    let shortcut = invocation::PlaybackShortcut::Start(id);
    let mut routes = previous.routes.iter().copied().filter(|route| route.shortcut != shortcut).collect::<Vec<_>>();
    anyhow::ensure!(routes.iter().all(|route| supported.contains(route)), "Another acknowledged playback shortcut changed.");
    if snapshot.sequence(id).and_then(|sequence| sequence.hotkey.as_ref()).is_some() {
        let route = supported.iter().find(|route| route.shortcut == shortcut).copied()
            .ok_or_else(|| anyhow::anyhow!("The start shortcut conflicts with a reservation or cannot be installed."))?;
        routes.push(route);
    }
    PlaybackShortcutReducer::new(routes.clone(), |_| false).map_err(|error| anyhow::anyhow!("{error:?}"))?;
    Ok(routes)
}

pub(super) enum SavedStartEdit {
    Set(Option<HotkeyChord>),
    Remove,
}

fn saved_start_binding_transaction(
    store: &SequenceStore, content: SequenceSnapshot,
    id: SequenceId, edit: SavedStartEdit,
    previous: &PlaybackShortcutInstallation,
    validate: impl Fn(&SequenceSnapshot) -> anyhow::Result<Vec<PlaybackShortcutRoute>>,
    fence: impl FnOnce() -> anyhow::Result<()>,
    mut replace: impl FnMut(&PlaybackShortcutInstallation, &[PlaybackShortcutRoute]) -> PlaybackReplacement,
) -> (SequenceSnapshot, Result<(), PlaybackChordEditError>) {
    let Some(sequence) = content.sequence(id) else { return (content, Err(PlaybackChordEditError::refused("Saved sequence disappeared before the binding edit."))); };
    let mut candidate = content.clone();
    let removing = matches!(&edit, SavedStartEdit::Remove);
    match edit {
        SavedStartEdit::Set(desired) => {
            let mut draft = SequenceDraft::from_sequence(sequence);
            draft.hotkey = desired;
            if let Err(error) = candidate.upsert(draft) { return (content, Err(PlaybackChordEditError::refused(error))); }
        }
        SavedStartEdit::Remove => {
            if sequence.hotkey.is_none() || !candidate.remove(id) {
                return (content, Err(PlaybackChordEditError::refused("The saved start shortcut changed before removal.")));
            }
        }
    }
    let routes = match validate(&candidate) {
        Ok(routes) => routes,
        Err(error) => return (content, Err(PlaybackChordEditError::refused(error))),
    };
    if let Err(error) = fence() {
        return (content, Err(PlaybackChordEditError::refused(error)));
    }
    if let Err(error) = store.commit(&mut candidate) {
        return if store.load().is_ok_and(|fresh| fresh.hotkey_bindings() == content.hotkey_bindings()) {
            (content, Err(PlaybackChordEditError::refused(error)))
        } else {
            (content, Err(PlaybackChordEditError::uncertain(error)))
        };
    }

    let canonical_current = || store.load().ok().filter(|fresh| {
        fresh.hotkey_bindings() == candidate.hotkey_bindings()
            && (!removing || fresh.sequence(id).is_none())
            && validate(&fresh).is_ok_and(|fresh_routes| fresh_routes == routes)
    });
    let mut restoration = None;
    let failure = if canonical_current().is_none() {
        PlaybackChordEditError::refused("The canonical shortcut reservations changed before installation.")
    } else {
        match replace(previous, &routes) {
            PlaybackReplacement::Applied(installed) => {
                if let Some(fresh) = canonical_current() {
                    return (if removing { fresh } else { candidate }, Ok(()));
                }
                restoration = Some(installed);
                PlaybackChordEditError::refused("The canonical shortcut reservations changed during installation.")
            }
            PlaybackReplacement::NotApplied(reason) => PlaybackChordEditError::refused(reason),
            PlaybackReplacement::Unknown(reason) => return (candidate, Err(PlaybackChordEditError::uncertain(reason))),
        }
    };
    if let Some(installed) = restoration
        && !matches!(replace(&installed, &previous.routes), PlaybackReplacement::Applied(restored) if restored.routes == previous.routes)
    {
        return (candidate, Err(PlaybackChordEditError::uncertain("The prior playback shortcut routes could not be restored.")));
    }
    if let Err(error) = store.rollback_if_revision(candidate.revision(), &content) {
        return (candidate, Err(PlaybackChordEditError::uncertain(format!("{} The saved binding could not be rolled back: {error}.", failure.message))));
    }
    match store.load() {
        Ok(restored) if candidate.revision().checked_add(1) == Some(restored.revision())
            && restored.hotkey_bindings() == content.hotkey_bindings() => (restored, Err(failure)),
        _ => (content, Err(PlaybackChordEditError::uncertain("The restored sequence revision could not be confirmed."))),
    }
}

pub(super) fn edit_saved_start_binding(
    owner: &invocation::Owner, root: &multi_launcher::platform::app_data::AppDataRoot, path: &str,
    store: &SequenceStore, content: SequenceSnapshot,
    id: SequenceId, edit: SavedStartEdit,
    admission: &RestartAdmission,
) -> (SequenceSnapshot, Result<(), PlaybackChordEditError>) {
    let Some((_, previous)) = owner.playback_installation() else {
        return (content, Err(PlaybackChordEditError::refused("The playback shortcut observer is unavailable.")));
    };
    let Some(active) = owner.active_routes() else { return (content, Err(PlaybackChordEditError::refused("The launcher shortcut owner is unavailable."))); };
    let fenced = std::cell::Cell::new(false);
    let result = saved_start_binding_transaction(store, content, id, edit, &previous,
        |snapshot| Settings::with_current(path, |settings, _| {
            if admission.is_fenced() || owner.active_routes() != Some(active) {
                return Err("The launcher shortcut owner changed.".into());
            }
            saved_start_routes(root, settings, active, &previous, snapshot, id).map_err(|error| error.to_string())
        }).map_err(anyhow::Error::msg),
        || {
            anyhow::ensure!(!admission.is_fenced() && owner.active_routes() == Some(active)
                && owner.playback_installation().is_some_and(|(_, installed)| installed == previous),
                "The acknowledged playback shortcut owner changed.");
            physical_paste_bridge().begin_source_publication();
            fenced.set(true);
            Ok(())
        },
        |expected, routes| replace_playback_installation(owner, expected, routes),
    );
    if fenced.get() && !result.1.as_ref().is_err_and(|error| error.uncertain) {
        physical_paste_bridge().finish_source_publication();
        let _ = settle_passive_policy(owner, root, path, admission);
    }
    result
}

type MembershipResult = Result<multi_launcher::settings::PluginMembershipAcknowledgement, multi_launcher::settings::PluginMembershipError>;
pub(super) type PasteMembershipOutcome = (MembershipResult, Option<PlaybackShortcutInstallation>);

fn membership_playback_routes(
    root: &multi_launcher::platform::app_data::AppDataRoot, settings: &Settings,
    active: (u64, Hotkey, Option<Hotkey>),
) -> anyhow::Result<Vec<PlaybackShortcutRoute>> {
    let (base, routes, _) = read_route_reservations(root, settings).map_err(|error| anyhow::anyhow!(error.to_string()))?;
    let help = admit_quick_help_shortcut(settings.help_hotkey.as_deref(), base.launcher,
        settings.experimental_jump_mode_enabled, settings.jump_mode_activation_chord).shortcut.map(|help| help.hotkey);
    anyhow::ensure!(base.launcher == active.1 && help == active.2, "Launcher or Quick Help reservations changed.");
    let supported = supported_playback_routes(&routes, settings).into_iter()
        .map(|(shortcut, hotkey)| PlaybackShortcutRoute { shortcut, hotkey }).collect::<Vec<_>>();
    // The stock resolver may omit conflicting default controls, and the
    // observer filters unsupported chords. Compare this exact supported set
    // with the installation when admitting a membership transition.
    PlaybackShortcutReducer::new(supported.clone(), |_| false).map_err(|error| anyhow::anyhow!("{error:?}"))?;
    Ok(supported)
}

fn same_playback_routes(left: &[PlaybackShortcutRoute], right: &[PlaybackShortcutRoute]) -> bool {
    left.len() == right.len() && left.iter().all(|route| right.contains(route))
        && right.iter().all(|route| left.contains(route))
}

fn settle_paste_membership_routes(
    ack: multi_launcher::settings::PluginMembershipAcknowledgement,
    previous: &PlaybackShortcutInstallation, routes: &[PlaybackShortcutRoute],
    canonical: impl Fn() -> bool,
    restore: impl FnOnce(&multi_launcher::settings::PluginMembershipSnapshot) -> Result<(), multi_launcher::settings::PluginMembershipError>,
    mut replace: impl FnMut(&PlaybackShortcutInstallation, &[PlaybackShortcutRoute]) -> PlaybackReplacement,
) -> PasteMembershipOutcome {
    use multi_launcher::settings::PluginMembershipError as E;
    let rollback = |reason: String, installed: PlaybackShortcutInstallation| match restore(&ack.snapshot) {
        Ok(()) => (Err(E::Store(reason)), Some(installed)),
        Err(error) => (Err(E::CommittedUnverified(format!("{reason} Membership rollback failed: {error}"))), None),
    };
    if !canonical() {
        return rollback("Shortcut reservations changed before installation.".into(), previous.clone());
    }
    match replace(previous, routes) {
        PlaybackReplacement::NotApplied(reason) => rollback(reason, previous.clone()),
        PlaybackReplacement::Unknown(reason) => (Err(E::CommittedUnverified(reason)), None),
        PlaybackReplacement::Applied(installed) if canonical() => (Ok(ack), Some(installed)),
        PlaybackReplacement::Applied(installed) => match replace(&installed, &previous.routes) {
            PlaybackReplacement::Applied(restored) if same_playback_routes(&restored.routes, &previous.routes) =>
                rollback("Shortcut reservations changed during installation. Prior shortcuts restored.".into(), restored),
            _ => (Err(E::CommittedUnverified("Prior playback shortcuts could not be restored.".into())), None),
        },
    }
}

pub(super) fn save_paste_membership(
    owner: &invocation::Owner, root: &multi_launcher::platform::app_data::AppDataRoot, path: &str,
    baseline: &multi_launcher::settings::PluginMembershipSnapshot,
    request: multi_launcher::settings::PluginMembershipRequest,
    previous: &PlaybackShortcutInstallation, token: &multi_launcher::settings::SettingsBooleanSaveToken,
    admission: &RestartAdmission, current: &dyn Fn() -> bool,
) -> PasteMembershipOutcome {
    use multi_launcher::settings::PluginMembershipError as E;
    let refused = |reason: String| (Err(E::Store(reason)), Some(previous.clone()));
    let Some(active) = owner.active_routes() else { return refused("Launcher shortcut owner unavailable.".into()); };
    if !owner.playback_installation().is_some_and(|(_, installed)| installed == *previous) || !current() {
        return refused("Playback shortcut owner changed.".into());
    }
    let desired = match baseline.propose(request) { Ok(desired) => desired, Err(error) => return (Err(error), Some(previous.clone())) };
    let validate = |settings: &Settings| -> anyhow::Result<Vec<PlaybackShortcutRoute>> {
        anyhow::ensure!(settings.enabled_plugins == baseline.enabled && settings.plugin_dirs == baseline.plugin_dirs,
            "Plugin membership changed.");
        let prior = membership_playback_routes(root, settings, active)?;
        anyhow::ensure!(same_playback_routes(&prior, &previous.routes), "Installed playback shortcuts changed.");
        let mut candidate = settings.clone();
        candidate.enabled_plugins = Some(desired.clone());
        membership_playback_routes(root, &candidate, active)
    };
    let routes = match Settings::with_current(path, |settings, _| validate(settings).map_err(|error| error.to_string())) {
        Ok(routes) => routes, Err(error) => return refused(error),
    };
    let current_owner = || current() && owner.active_routes() == Some(active)
        && owner.playback_installation().is_some_and(|(_, installed)| installed == *previous);
    if !current_owner() { return refused("Playback shortcut owner changed.".into()); }
    physical_paste_bridge().begin_source_publication();
    let saved = Settings::save_plugin_membership_cancellable(std::path::Path::new(path), baseline, request, token, &current_owner);
    let result = match saved {
        Err(error @ E::CommittedUnverified(_)) => (Err(error), None),
        Err(error) => (Err(error), Some(previous.clone())),
        Ok(ack) => {
            let canonical = || Settings::plugin_membership_snapshot(path).is_ok_and(|snapshot| snapshot == ack.snapshot)
                && current() && owner.active_routes() == Some(active)
                && Settings::with_current(path, |settings, _| {
                    let mut prior = settings.clone();
                    prior.enabled_plugins = baseline.enabled.clone();
                    Ok(settings.enabled_plugins.as_ref() == Some(&desired)
                        && membership_playback_routes(root, &prior, active).is_ok_and(|r| same_playback_routes(&r, &previous.routes))
                        && membership_playback_routes(root, settings, active).is_ok_and(|r| same_playback_routes(&r, &routes)))
                }).unwrap_or(false);
            settle_paste_membership_routes(ack.clone(), previous, &routes, canonical,
                |written| Settings::restore_plugin_membership_checked(std::path::Path::new(path), written, baseline),
                |expected, routes| replace_playback_installation(owner, expected, routes))
        }
    };
    if result.1.is_some() {
        physical_paste_bridge().finish_source_publication();
        let _ = settle_passive_policy(owner, root, path, admission);
    }
    result
}

pub(super) type PlaybackChordOutcome = (
    Result<PlaybackChordSnapshot, PlaybackChordEditError>,
    Option<PlaybackShortcutInstallation>,
);

fn playback_chord_transaction(
    path: &str, prior: &PlaybackChordSnapshot, desired: PlaybackChords, previous: &PlaybackShortcutInstallation,
    validate: impl Fn(&Settings) -> anyhow::Result<Vec<PlaybackShortcutRoute>>,
    current: impl Fn() -> bool, fence: impl Fn(),
    replace: impl FnMut(&PlaybackShortcutInstallation, &[PlaybackShortcutRoute]) -> PlaybackReplacement,
) -> PlaybackChordOutcome {
    let candidate = match prior.replacement(desired) {
        Ok(candidate) => candidate,
        Err(error) => return (Err(PlaybackChordEditError::refused(error)), Some(previous.clone())),
    };
    let mut routes = Vec::new();
    let write_admitted = std::cell::Cell::new(false);
    let persist = Settings::compare_exchange_playback_chords(path, prior, &candidate, |settings| {
        routes = validate(settings)?;
        Ok(())
    }, || {
        if !current() { return false; }
        fence();
        write_admitted.set(true);
        true
    });
    let written = match persist {
        Ok((written, _)) => written,
        Err(error) => {
            if !write_admitted.get() || Settings::playback_chord_snapshot(path).is_ok_and(|observed| observed == *prior) {
                return (Err(PlaybackChordEditError::refused(error)), Some(previous.clone()));
            }
            return (Err(PlaybackChordEditError::uncertain(error)), None);
        }
    };
    let canonical_current = || Settings::with_exact_playback_chords(path, &written, |settings| {
        Ok(current() && validate(settings)? == routes)
    }).unwrap_or(false);
    let (result, installation) = settle_playback_change(previous, &routes, canonical_current,
        || Settings::compare_exchange_playback_chords(path, &written, prior, |_| Ok(()), &current).map(|_| ()),
        replace);
    (result.map(|()| written), installation)
}

fn settle_playback_change(
    previous: &PlaybackShortcutInstallation, routes: &[PlaybackShortcutRoute],
    canonical_current: impl Fn() -> bool,
    rollback: impl FnOnce() -> anyhow::Result<()>,
    mut replace: impl FnMut(&PlaybackShortcutInstallation, &[PlaybackShortcutRoute]) -> PlaybackReplacement,
) -> (Result<(), PlaybackChordEditError>, Option<PlaybackShortcutInstallation>) {
    let inverse = |reason: String, confirmed: PlaybackShortcutInstallation| match rollback() {
        Ok(()) => (Err(PlaybackChordEditError::refused(reason)), Some(confirmed)),
        Err(error) => (Err(PlaybackChordEditError::uncertain(format!("{reason} Rollback failed: {error}."))), None),
    };
    let exact = |from: &PlaybackShortcutInstallation, installed: &PlaybackShortcutInstallation, expected: &[PlaybackShortcutRoute]| {
        installed.generation.observer == from.generation.observer
            && from.generation.routes.checked_add(1) == Some(installed.generation.routes)
            && installed.routes == expected
    };
    if !canonical_current() {
        return inverse("Shortcut reservations changed before installation.".into(), previous.clone());
    }
    match replace(previous, routes) {
        PlaybackReplacement::NotApplied(reason) => inverse(reason, previous.clone()),
        PlaybackReplacement::Unknown(reason) => (Err(PlaybackChordEditError::uncertain(reason)), None),
        PlaybackReplacement::Applied(installed) if !exact(previous, &installed, routes) =>
            (Err(PlaybackChordEditError::uncertain("Unexpected playback installation receipt.")), None),
        PlaybackReplacement::Applied(installed) if canonical_current() => (Ok(()), Some(installed)),
        PlaybackReplacement::Applied(installed) => match replace(&installed, &previous.routes) {
            PlaybackReplacement::Applied(restored) if exact(&installed, &restored, &previous.routes) =>
                inverse("Shortcut reservations changed during installation. Prior shortcuts restored.".into(), restored),
            _ => (Err(PlaybackChordEditError::uncertain("The prior playback shortcut routes could not be restored.")), None),
        },
    }
}

type MainPlaybackOutcome = (
    Result<(MainPreferencesAcknowledgement, PlaybackChordSnapshot), ScopedSettingsError>,
    Option<PlaybackShortcutInstallation>,
);

fn main_playback_error(error: anyhow::Error) -> ScopedSettingsError {
    error.downcast::<ScopedSettingsError>().unwrap_or_else(|error| ScopedSettingsError::Store(error.to_string()))
}

fn main_playback_transaction(
    prepared: PreparedMainPlayback, token: &SettingsBooleanSaveToken, previous: &PlaybackShortcutInstallation,
    validate: impl Fn(&Settings) -> anyhow::Result<Vec<PlaybackShortcutRoute>>,
    current: impl Fn() -> bool, fence: impl Fn(),
    replace: impl FnMut(&PlaybackShortcutInstallation, &[PlaybackShortcutRoute]) -> PlaybackReplacement,
) -> MainPlaybackOutcome {
    let routes = match validate(prepared.settings()) {
        Ok(routes) => routes,
        Err(error) => return (Err(main_playback_error(error)), Some(previous.clone())),
    };
    // A main Save must not silently retire an independently owned saved Start.
    if previous.routes.iter().any(|route| matches!(route.shortcut, invocation::PlaybackShortcut::Start(_))
        && !routes.contains(route))
    {
        return (Err(ScopedSettingsError::Store("A saved playback shortcut changed before Save.".into())), Some(previous.clone()));
    }
    if let Err(error) = prepared.install(token, &|| {
        if !current() { return false; }
        fence();
        true
    }) {
        let error = main_playback_error(error);
        let confirmed = (!matches!(error, ScopedSettingsError::CommittedUnverified(_))).then(|| previous.clone());
        return (Err(error), confirmed);
    }
    let canonical_current = || current()
        && validate(prepared.settings()).is_ok_and(|now| now == routes)
        && prepared.canonical_current();
    let (result, installation) = settle_playback_change(previous, &routes, canonical_current,
        || prepared.rollback(), replace);
    let result = result.map(|()| prepared.into_receipt()).map_err(|error| {
        if error.uncertain { ScopedSettingsError::CommittedUnverified(error.message) }
        else { ScopedSettingsError::Store(error.message) }
    });
    (result, installation)
}

pub(super) fn save_main_playback(
    owner: &invocation::Owner, root: &multi_launcher::platform::app_data::AppDataRoot, path: &str,
    baseline: PlaybackChordSnapshot, expected: PlaybackChordSnapshot, admission: &RestartAdmission,
    paused: Option<&PlaybackShortcutInstallation>, changes: &[ScopedSettingChange],
    omni: Option<&(OmniPreferencesSnapshot, OmniSearchSettings)>,
    screenshot: Option<&(ScreenshotPreferencesSnapshot, ScreenshotPluginSettings)>,
    token: &SettingsBooleanSaveToken,
) -> MainPlaybackOutcome {
    let Some((_, previous)) = owner.playback_installation() else {
        return (Err(ScopedSettingsError::Store("The playback shortcut observer is unavailable.".into())), None);
    };
    if paused.is_some_and(|paused| paused != &previous) {
        return (Err(ScopedSettingsError::CommittedUnverified("The paused playback installation changed before Save.".into())), None);
    }
    let Some(active) = owner.active_routes() else {
        return (Err(ScopedSettingsError::Store("The launcher shortcut owner is unavailable.".into())), Some(previous));
    };
    let prepared = match Settings::prepare_main_playback(std::path::Path::new(path), changes, omni, screenshot, &baseline, &expected) {
        Ok(prepared) => prepared,
        Err(error) => return (Err(main_playback_error(error)), Some(previous)),
    };
    let fenced = std::cell::Cell::new(false);
    let result = main_playback_transaction(prepared, token, &previous,
        |settings| validated_playback_edit(root, settings, active, &previous),
        || !admission.is_fenced() && owner.active_routes() == Some(active),
        || if !fenced.replace(true) { physical_paste_bridge().begin_source_publication(); },
        |expected, routes| replace_playback_installation(owner, expected, routes),
    );
    if fenced.get() && result.1.is_some() {
        physical_paste_bridge().finish_source_publication();
        let _ = settle_passive_policy(owner, root, path, admission);
    }
    result
}

pub(super) fn save_playback_chords(
    owner: &invocation::Owner, root: &multi_launcher::platform::app_data::AppDataRoot, path: &str,
    baseline: PlaybackChordSnapshot, desired: PlaybackChords, admission: &RestartAdmission,
    expected: Option<&PlaybackShortcutInstallation>,
) -> PlaybackChordOutcome {
    let Some((_, previous)) = owner.playback_installation() else {
        return (Err(PlaybackChordEditError::refused("The playback shortcut observer is unavailable.")), None);
    };
    if expected.is_some_and(|expected| expected != &previous) {
        return (Err(PlaybackChordEditError::uncertain("The playback shortcut installation changed before Save.")), None);
    }
    let Some(active) = owner.active_routes() else {
        return (Err(PlaybackChordEditError::refused("The launcher shortcut owner is unavailable.")), None);
    };
    let fenced = std::cell::Cell::new(false);
    let result = playback_chord_transaction(path, &baseline, desired, &previous,
        |settings| validated_playback_edit(root, settings, active, &previous),
        || !admission.is_fenced() && owner.active_routes() == Some(active),
        || if !fenced.replace(true) { physical_paste_bridge().begin_source_publication(); },
        |expected, routes| replace_playback_installation(owner, expected, routes),
    );
    if fenced.get() && result.1.is_some() {
        physical_paste_bridge().finish_source_publication();
        let _ = settle_passive_policy(owner, root, path, admission);
    }
    result
}

#[derive(PartialEq)]
struct PassivePolicySources {
    routes: crate::HotkeyRouteDependencies,
    bindings: Vec<SequenceHotkeyBinding>,
    availability: PhysicalPasteAvailability,
    paste_enabled: bool,
}

fn passive_policy_sources(settings: &Settings, bindings: Vec<SequenceHotkeyBinding>) -> Result<PassivePolicySources, &'static str> {
    if settings.radial.enabled
        || settings.experimental_jump_mode_enabled
        || settings.enabled_plugins.as_ref().is_none_or(|plugins| {
            plugins.contains("mkmacro") || plugins.contains("MultiManager")
        })
    {
        return Err("unfenced configured sources");
    }
    let radial = crate::RadialDocument::starter();
    let (routes, sequences, _) = crate::resolve_hotkey_route_reservations(settings, &radial, None, Some(&bindings))
        .map_err(|_| "canonical route validation failed")?;
    Ok(PassivePolicySources {
        routes: crate::HotkeyRouteDependencies::from_routes(settings, &routes, &sequences),
        bindings,
        availability: crate::physical_paste_availability(settings, &radial, None, &sequences),
        paste_enabled: settings.enabled_plugins.as_ref().is_none_or(|plugins| plugins.contains("paste_sequence")),
    })
}

pub(super) fn settle_passive_policy(
    owner: &invocation::Owner,
    root: &multi_launcher::platform::app_data::AppDataRoot,
    settings_path: &str,
    admission: &RestartAdmission,
) -> Option<ObservedPastePolicy> {
    let bridge = physical_paste_bridge();
    let revision = bridge.route_revision();
    let Some(observer_epoch) = bridge.live_observer_epoch() else {
        tracing::info!(availability = "unknown", cause = "observer unavailable", acknowledged = false, "GPUI physical paste policy settlement");
        return None;
    };
    let active = owner.active_routes()?;
    let result = Settings::with_current(settings_path, |settings, recheck| {
        let read_sources = |settings: &Settings| {
            let bindings = saved_bindings(root.path(), settings).map_err(|_| "saved bindings unreadable")?;
            passive_policy_sources(settings, bindings)
        };
        let (availability, cause, paste_enabled) = match read_sources(settings) {
            Ok(sources) => {
                let latest = recheck().map_err(|_| "Settings recheck failed".to_owned())?;
                match read_sources(&latest) {
                    Ok(check) if check == sources && active.1 == sources.routes.launcher
                        && active.2 == sources.routes.help => (sources.availability, "canonical sources matched", sources.paste_enabled),
                    _ => (PhysicalPasteAvailability::Unknown, "canonical sources or polling routes changed", false),
                }
            }
            Err(cause) => (PhysicalPasteAvailability::Unknown, cause, false),
        };
        let class = match availability {
            PhysicalPasteAvailability::Unknown => "unknown",
            PhysicalPasteAvailability::Available => "available",
            PhysicalPasteAvailability::Conflict { .. } => "conflict",
        };
        let policy = PhysicalPastePolicy { revision, availability };
        let acknowledged = owner.acknowledge_physical_paste_policy(active, observer_epoch, &policy, admission);
        let proof = (acknowledged && paste_enabled).then(|| bridge.observed_paste_policy(revision, observer_epoch)).flatten();
        Ok((class, cause, acknowledged, proof))
    });
    let (availability, cause, acknowledged, proof) = result.unwrap_or(("unknown", "Settings unreadable", false, None));
    tracing::info!(availability, cause, acknowledged, "GPUI physical paste policy settlement");
    proof
}

// The listener is replaced off the UI thread. Acknowledge Jump only once
// the foreground owner has also published the new local configuration.
pub(super) struct JumpPublication {
    pub values: JumpPreferences,
    pub help: QuickHelpShortcutAdmission,
    pub launcher_display: Option<String>,
    request: multi_launcher::hotkey::reconfiguration::HotkeyApplicationRequest,
    applied: AppliedHotkeyReconfiguration,
    playback_settlement: Option<(Arc<invocation::Owner>, multi_launcher::platform::app_data::AppDataRoot, String, Arc<RestartAdmission>)>,
}

impl JumpPublication {
    pub fn complete(self) {
        if let Some((owner, root, path, admission)) = self.playback_settlement {
            physical_paste_bridge().finish_source_publication();
            let _ = settle_passive_policy(&owner, &root, &path, &admission);
        }
        let _ = self.request.complete_applied(self.applied);
    }
}

pub(super) struct Runtime {
    active_jump: JumpPreferences,
    publication: Option<JumpPublication>,
    owner: Arc<invocation::Owner>,
    root: multi_launcher::platform::app_data::AppDataRoot,
    settings_path: String,
    visibility: RootVisibility,
    native: NativeWindow,
    admission: Arc<RestartAdmission>,
    wake: Sender<()>,
    prepared: Option<Prepared>,
    applied: Option<HotkeyReconfigurationId>,
    deferred: Option<HotkeyRuntimeMessage>,
}

/// Survives the GPUI task and owns the receiver until Settings workers settle.
pub(super) struct Coordinator {
    receiver: multi_launcher::hotkey::reconfiguration::HotkeyReconfigurationReceiver,
    runtime: Runtime,
    pending: Option<HotkeyRuntimeMessage>,
    claimed: Option<HotkeyRuntimeMessage>,
    queued: std::collections::VecDeque<HotkeyRuntimeMessage>,
}

impl Coordinator {
    pub fn new(
        receiver: multi_launcher::hotkey::reconfiguration::HotkeyReconfigurationReceiver,
        runtime: Runtime,
    ) -> Self {
        Self {
            receiver,
            runtime,
            pending: None,
            claimed: None,
            queued: std::collections::VecDeque::new(),
        }
    }
    pub fn next(&mut self) -> Option<HotkeyRuntimeMessage> {
        if let Some(message) = self.claimed.take() {
            if self.pending.is_none() {
                self.pending = Some(message);
            } else {
                self.queued.push_front(message);
            }
        }
        if let Some(HotkeyRuntimeMessage::Apply(application)) = self.pending.as_ref() {
            let id = application.request_id();
            if let Some(index) = self.queued.iter().position(|message| matches!(message, HotkeyRuntimeMessage::Cancel(cancellation) if cancellation.request_id() == id)) {
                return self.queued.remove(index);
            }
            while let Ok(Some(message)) = self.receiver.try_recv() {
                match message {
                    HotkeyRuntimeMessage::Cancel(cancellation)
                        if cancellation.request_id() == id =>
                    {
                        return Some(HotkeyRuntimeMessage::Cancel(cancellation));
                    }
                    other => self.queued.push_back(other),
                }
            }
        }
        self.pending
            .take()
            .or_else(|| self.queued.pop_front())
            .or_else(|| self.receiver.try_recv().ok().flatten())
    }
    pub fn stage_next(&mut self, turn: &mut invocation::Turn) -> bool {
        if self.claimed.is_none() {
            self.claimed = self.next();
        }
        if self.claimed.is_some() && let Some(prepared) = &self.runtime.prepared {
            turn.drain_installed_for(&self.runtime.owner, prepared.generation,
                matches!(prepared.stock_handoff, StockHandoff::Restoring { .. }));
        }
        self.claimed.is_some()
    }
    pub fn unclaim(&mut self) {
        if let Some(message) = self.claimed.take() {
            self.defer(message);
        }
    }
    pub fn handle_claimed(&mut self) -> Option<JumpPublication> {
        if let Some(message) = self.claimed.take() {
            self.handle(message);
        }
        self.runtime.publication.take()
    }
    pub fn defer(&mut self, message: HotkeyRuntimeMessage) {
        if self.pending.is_some() {
            self.queued.push_front(message);
        } else {
            self.pending = Some(message);
        }
    }
    pub fn handle(&mut self, message: HotkeyRuntimeMessage) {
        if let HotkeyRuntimeMessage::Cancel(mut cancellation) = message {
            let id = cancellation.request_id();
            if self.pending.as_ref().is_some_and(|message| matches!(message, HotkeyRuntimeMessage::Apply(application) if application.request_id() == id)) {
                cancellation.defer_terminal();
                if self.runtime.prepared.as_ref().is_some_and(|prepared|
                    !matches!(prepared.stock_handoff, StockHandoff::None)) {
                    return;
                }
                if let Some(HotkeyRuntimeMessage::Apply(application)) = self.pending.take() {
                    if self.runtime.prepared.as_ref().is_some_and(|prepared| prepared.id == id) { self.runtime.prepared = None; }
                    let _ = application.complete_restored(Error::TransactionCancelled);
                }
                return;
            }
            self.runtime
                .handle(HotkeyRuntimeMessage::Cancel(cancellation));
            return;
        }
        self.runtime.handle(message);
        if let Some(message) = self.runtime.take_deferred() {
            self.pending = Some(message);
        }
    }
    pub fn wait_and_drain(&mut self, timeout: Duration) {
        let message = self
            .next()
            .or_else(|| self.receiver.recv_timeout(timeout).ok().flatten());
        if let Some(message) = message {
            self.handle(message);
            // During shutdown the local surfaces have already been retired.
            if let Some(publication) = self.runtime.publication.take() {
                publication.complete();
            }
        }
    }
}

impl Runtime {
    pub fn new(
        owner: Arc<invocation::Owner>,
        root: multi_launcher::platform::app_data::AppDataRoot,
        settings_path: String,
        visibility: RootVisibility,
        native: NativeWindow,
        admission: Arc<RestartAdmission>,
        wake: Sender<()>,
        active_jump: JumpPreferences,
    ) -> Self {
        Self {
            active_jump,
            publication: None,
            owner,
            root,
            settings_path,
            visibility,
            native,
            admission,
            wake,
            prepared: None,
            applied: None,
            deferred: None,
        }
    }

    pub fn take_deferred(&mut self) -> Option<HotkeyRuntimeMessage> {
        self.deferred.take()
    }

    fn listener(
        &self,
        launcher: Hotkey,
        help: Option<Hotkey>,
        settings: &Settings,
    ) -> Result<invocation::Installed, Error> {
        let launcher = Arc::new(HotkeyTrigger::new(launcher));
        let visibility = self.visibility.clone();
        let native = self.native;
        let admission = self.admission.clone();
        let quick_help = help.map(|hotkey| {
            Arc::new(HotkeyTrigger::new_scoped(hotkey, move || {
                if admission.is_fenced() {
                    None
                } else {
                    visibility.current_visible_revision(native)
                }
            }))
        });
        let mut triggers = self.owner.polling_triggers(&launcher);
        triggers.extend(quick_help.iter().cloned());
        let stock = self.owner.stock_triggers(settings);
        triggers.extend(stock.polling());
        let listener =
            HotkeyTrigger::prepare_listener(triggers, "gpui-prepared", self.wake.clone())
                .map_err(Error::ListenerPreparation)?;
        Ok(invocation::Installed {
            revision: 0,
            listener,
            launcher,
            quick_help,
            stock,
        })
    }

    fn accepted_reservations(&self, settings: &Settings)
        -> Result<(multi_launcher::hotkey::validation::ValidatedHotkeyRoutes, Vec<crate::PasteSequenceHotkeyRoute>), Error>
    {
        let document = self.owner.accepted_document().ok_or(Error::RuntimeUnavailable)?;
        let bindings = saved_bindings(self.root.path(), settings)?;
        let (routes, sequences, _) = validate_route_reservations(&self.root, settings, &document, &bindings)?;
        Ok((routes, sequences))
    }

    fn reservations(&self, settings: &Settings) -> Result<(Hotkey, RouteDependencies), Error> {
        let (routes, sequences) = self.accepted_reservations(settings)?;
        if legacy_virtual_key(routes.launcher.key).is_none() {
            return Err(Error::Validation(
                "launcher key is unsupported by the GPUI polling listener".into(),
            ));
        }
        for (name, route) in [("quit", routes.quit), ("Quick Help", routes.help), ("recording Stop", routes.recording_stop)] {
            if route.is_some_and(|hotkey| legacy_virtual_key(hotkey.key).is_none()) {
                return Err(Error::Validation(format!("{name} key is unsupported by the GPUI polling listener.")));
            }
        }
        // The canonical route resolver rejects custom conflicts and omits
        // conflicting optional defaults. The observer is reconciled on Apply.
        let fingerprint = RouteDependencies {
            stock: crate::HotkeyRouteDependencies::from_routes(settings, &routes, &sequences),
            jump: JumpPreferences::from_settings(settings),
        };
        Ok((routes.launcher, fingerprint))
    }

    pub fn handle(&mut self, message: HotkeyRuntimeMessage) {
        match message {
            HotkeyRuntimeMessage::Prepare(request) => {
                let id = request.request_id();
                let result = (|| {
                    if self.admission.is_fenced() || self.prepared.is_some() {
                        return Err(Error::InvalidPhase);
                    }
                    if request.sequence_hotkey_bindings().is_some() {
                        return Err(Error::Validation(
                            "only the launcher shortcut can be changed".into(),
                        ));
                    }
                    let active = self
                        .owner
                        .active_routes()
                        .ok_or(Error::RuntimeUnavailable)?;
                    let current = Settings::read_current(&self.settings_path)
                        .map_err(|error| Error::Validation(error.to_string()))?;
                    let proposed = request.settings().clone();
                    if self.active_jump != JumpPreferences::from_settings(&current) {
                        return Err(Error::StaleGeneration);
                    }
                    let normalized = request.playback_edit().map(|edit| {
                        if !self.owner.owns_combined_playback_edit(edit.authority()) {
                            return Err(Error::StaleGeneration);
                        }
                        normalize_playback_edit(&current, &proposed, edit.before(), edit.after())
                    }).transpose()?;
                    let scoped = normalized.as_ref().unwrap_or(&proposed);
                    let in_scope = match (request.jump_baseline(), request.accompanying_shortcut()) {
                        (Some(jump), Some(shortcut)) => jump == &self.active_jump
                            && self.owner.matches_shortcut_at(active.0, shortcut)
                            && mixed_route_candidate(&current, scoped, shortcut),
                        (Some(baseline), None) => baseline == &self.active_jump && jump_only_candidate(&current, scoped),
                        (None, None) => shortcut_only_candidate(&current, scoped),
                        (None, Some(_)) => false,
                    };
                    if !in_scope {
                        return Err(Error::Validation("Shortcut settings changed outside the requested scope.".into()));
                    }
                    if current.hotkey() != active.1 {
                        return Err(Error::StaleGeneration);
                    }
                    let (launcher, fingerprint) = self.reservations(&proposed)?;
                    if self.owner.shared_launcher() && launcher != active.1 {
                        return Err(Error::Validation(
                            "Disable shared radial tap/hold and restart before changing the launcher shortcut.".into(),
                        ));
                    }
                    if self.owner.playback_replacement_fenced()
                        || (request.playback_edit().is_none() && self.owner.playback_edit_blocked()) {
                        return Err(Error::Validation("Wait for the playback shortcut replacement to settle.".into()));
                    }
                    let playback = request.playback_edit().map(|edit| {
                        let (_, previous) = self.owner.playback_installation().ok_or(Error::RuntimeUnavailable)?;
                        let (_, sequences) = self.accepted_reservations(&proposed)?;
                        let desired = validated_playback_routes(&sequences, &proposed, &previous)
                            .map_err(|error| Error::Validation(error.to_string()))?;
                        if previous.routes.iter().any(|route| matches!(route.shortcut, invocation::PlaybackShortcut::Start(_))
                            && !desired.contains(route)) {
                            return Err(Error::Validation("A saved playback shortcut changed before Save.".into()));
                        }
                        Ok(PreparedPlayback { edit: edit.clone(), previous, desired })
                    }).transpose()?;
                    if self.owner.playback_route_conflicts(launcher) || stock_playback_conflict(&self.owner, &proposed) {
                        return Err(Error::Validation(
                            "shortcut conflicts with an active Paste Sequence shortcut".into(),
                        ));
                    }
                    let help = admit_quick_help_shortcut(
                        proposed.help_hotkey.as_deref(),
                        launcher,
                        proposed.experimental_jump_mode_enabled,
                        proposed.jump_mode_activation_chord,
                    );
                    let proposed_help = help.shortcut.as_ref().map(|shortcut| shortcut.hotkey);
                    if proposed.help_hotkey.is_some() && proposed_help.is_none()
                        && proposed.help_hotkey != current.help_hotkey {
                        return Err(Error::Validation("Quick Help shortcut is invalid or conflicts with another route.".into()));
                    }
                    let jump_only = request.jump_baseline().is_some() && request.accompanying_shortcut().is_none();
                    if proposed.help_hotkey == current.help_hotkey && launcher_changes_active_help(jump_only, active.2, proposed_help) {
                        return Err(Error::Validation(
                            "launcher shortcut conflicts with the current Quick Help route".into(),
                        ));
                    }
                    let generation = active.0.checked_add(1).ok_or_else(|| {
                        Error::RuntimeTransition("hotkey generation exhausted".into())
                    })?;
                    let candidate = self.listener(launcher, proposed_help, &proposed)?;
                    let fallback = self.listener(active.1, active.2, &current)?;
                    if !self.owner.mark_directory_pending(generation) {
                        return Err(Error::RuntimeTransition("Another shortcut or Radial handoff is pending.".into()));
                    }
                    let _ = self.wake.send(());
                    Ok(Prepared {
                        _directory_pending: DirectoryPending {
                            owner: self.owner.clone(), generation, wake: self.wake.clone(),
                        },
                        id,
                        generation,
                        base_revision: active.0,
                        fingerprint,
                        launcher,
                        hotkey_value: proposed.hotkey.clone(),
                        help,
                        candidate: Some(candidate),
                        fallback: Some(fallback),
                        stock_handoff: StockHandoff::None,
                        playback,
                    })
                })();
                match result {
                    Ok(prepared) => {
                        let acknowledgement = PreparedHotkeyReconfiguration {
                            request_id: id,
                            generation: HotkeyRuntimeGeneration(prepared.generation),
                            shared_invocation: false,
                        };
                        self.prepared = Some(prepared);
                        if request.complete(Ok(acknowledgement)).is_err() {
                            self.prepared = None;
                        }
                    }
                    Err(error) => {
                        let _ = request.complete(Err(error));
                    }
                }
            }
            HotkeyRuntimeMessage::Apply(request) => {
                let Some(mut prepared) = self.prepared.take() else {
                    let _ = request.complete_restored(Error::StaleGeneration);
                    return;
                };
                if request.request_id() != prepared.id
                    || request.generation().0 != prepared.generation
                {
                    self.prepared = Some(prepared);
                    let _ = request.complete_restored(Error::StaleGeneration);
                    return;
                }
                let mut owner_error: Option<(bool, String)> = None;
                match std::mem::replace(&mut prepared.stock_handoff, StockHandoff::None) {
                    StockHandoff::Applying { receipt, previous, next } => match receipt.try_complete() {
                        None => {
                            prepared.stock_handoff = StockHandoff::Applying { receipt, previous, next };
                            self.prepared = Some(prepared);
                            self.deferred = Some(HotkeyRuntimeMessage::Apply(request));
                            return;
                        }
                        Some(Ok(())) => {
                            self.owner.confirm_related(next);
                            prepared.stock_handoff = StockHandoff::Installed(previous);
                            if prepared.playback.as_mut().is_some_and(|edit| !edit.adopt_reload(&self.owner)) {
                                owner_error = Some((false, "Playback installation changed during listener reload.".into()));
                            }
                        }
                        Some(Err(error)) => {
                            let _ = request.complete_restoration_unavailable(Error::RuntimeTransition(error));
                            return;
                        }
                    },
                    StockHandoff::Restoring { receipt, previous, failure, certain } => {
                        match receipt.try_complete() {
                            None => {
                                prepared.stock_handoff = StockHandoff::Restoring { receipt, previous, failure, certain };
                                self.prepared = Some(prepared);
                                self.deferred = Some(HotkeyRuntimeMessage::Apply(request));
                            }
                            Some(Ok(())) => {
                                self.owner.confirm_related(previous);
                                let certain = certain && prepared.playback.as_mut()
                                    .is_none_or(|edit| edit.adopt_reload(&self.owner));
                                if certain { let _ = request.complete_restored(Error::RuntimeTransition(failure)); }
                                else { let _ = request.complete_restoration_unavailable(Error::RuntimeTransition(failure)); }
                            }
                            Some(Err(error)) => {
                                let _ = request.complete_restoration_unavailable(Error::RuntimeTransition(format!("{failure}; shared shortcut restoration failed: {error}")));
                            }
                        }
                        return;
                    }
                    other => prepared.stock_handoff = other,
                }
                if matches!(prepared.stock_handoff, StockHandoff::None) {
                    let valid = Settings::with_current(&self.settings_path, |current, _| {
                        let (launcher, fingerprint) = self.reservations(current).map_err(|e| e.to_string())?;
                        Ok(current.hotkey == request.settings().hotkey
                            && same_other_routes(current, request.settings())
                            && JumpPreferences::from_settings(current) == prepared.fingerprint.jump
                            && launcher == prepared.launcher && fingerprint == prepared.fingerprint)
                    }).unwrap_or(false);
                    if !valid {
                        let _ = request.complete_restored(Error::StaleGeneration);
                        return;
                    }
                    let sequences = match self.accepted_reservations(request.settings()) {
                        Ok((_, sequences)) => sequences,
                        Err(error) => { let _ = request.complete_restored(error); return; }
                    };
                    if prepared.playback.as_ref().is_some_and(|edit| !edit.current(&self.owner, request.settings())) {
                        let _ = request.complete_restored(Error::StaleGeneration);
                        return;
                    }
                    match self.owner.begin_stock_handoff(request.settings(), &sequences,
                        prepared.playback.as_ref().map(|edit| edit.desired.as_slice())) {
                        Ok(Some((receipt, previous, next))) => {
                            prepared.stock_handoff = StockHandoff::Applying { receipt, previous, next };
                            self.prepared = Some(prepared);
                            self.deferred = Some(HotkeyRuntimeMessage::Apply(request));
                            return;
                        }
                        Ok(None) => {}
                        Err(error) => {
                            let _ = request.complete_restoration_unavailable(Error::RuntimeTransition(error));
                            return;
                        }
                    }
                }
                let mut playback_swap = None;
                let mut playback_fenced = false;
                let claim = Settings::with_current(&self.settings_path, |current, recheck| {
                    if let Some((_, error)) = &owner_error { return Err(error.clone()); }
                    let blocked = match &prepared.playback {
                        Some(edit) => !edit.current(&self.owner, current),
                        None => self.owner.playback_edit_blocked(),
                    };
                    if self.admission.is_fenced() || blocked {
                        return Err("hotkey transaction cancelled".into());
                    }
                    if stock_playback_conflict(&self.owner, current) {
                        return Err("A stock shortcut conflicts with an active Paste Sequence shortcut.".into());
                    }
                    if !exact_launcher_leaf(
                        &prepared.hotkey_value,
                        &request.settings().hotkey,
                        &current.hotkey,
                    ) || current.hotkey() != prepared.launcher
                        || !same_other_routes(current, request.settings())
                        || JumpPreferences::from_settings(current) != JumpPreferences::from_settings(request.settings())
                    {
                        return Err("hotkey settings changed before Apply".into());
                    }
                    let (launcher, fingerprint) = self
                        .reservations(current)
                        .map_err(|error| error.to_string())?;
                    if launcher != prepared.launcher || fingerprint != prepared.fingerprint {
                        return Err("hotkey reservations changed before Apply".into());
                    }
                    let latest = recheck()?;
                    if !exact_launcher_leaf(
                        &prepared.hotkey_value,
                        &request.settings().hotkey,
                        &latest.hotkey,
                    ) || latest.hotkey() != prepared.launcher
                        || !same_other_routes(&latest, current)
                        || JumpPreferences::from_settings(&latest) != JumpPreferences::from_settings(current)
                    {
                        return Err("hotkey settings changed before replacement".into());
                    }
                    if prepared.playback.is_some() || self.active_jump != prepared.fingerprint.jump {
                        if let Some((_, previous)) = self.owner.playback_installation() {
                            let desired = if let Some(edit) = &prepared.playback {
                                let (_, sequences) = self.accepted_reservations(current).map_err(|error| error.to_string())?;
                                let desired = validated_playback_routes(&sequences, current, &previous)
                                    .map_err(|error| error.to_string())?;
                                if previous != edit.previous || desired != edit.desired {
                                    return Err("Playback shortcuts changed before Apply.".into());
                                }
                                desired
                            } else {
                                let (_, routes, _) = read_route_reservations(&self.root, current)
                                    .map_err(|error| error.to_string())?;
                                supported_playback_routes(&routes, current).into_iter()
                                .map(|(shortcut, hotkey)| PlaybackShortcutRoute { shortcut, hotkey })
                                .filter(|route| !matches!(route.shortcut, invocation::PlaybackShortcut::Start(_))
                                    || previous.routes.contains(route))
                                .collect::<Vec<_>>()
                            };
                            if previous.routes.iter().any(|route| {
                                matches!(route.shortcut, invocation::PlaybackShortcut::Start(_))
                                    && !desired.contains(route)
                            }) {
                                return Err("A saved playback shortcut changed before Apply.".into());
                            }
                            if desired != previous.routes {
                                physical_paste_bridge().begin_source_publication();
                                playback_fenced = true;
                                match replace_playback_installation(&self.owner, &previous, &desired) {
                                    PlaybackReplacement::Applied(installed) => playback_swap = Some((previous, installed)),
                                    PlaybackReplacement::NotApplied(reason) => return Err(reason),
                                    PlaybackReplacement::Unknown(reason) => {
                                        owner_error = Some((false, reason));
                                        return Err("Playback shortcut replacement was unconfirmed.".into());
                                    }
                                }
                            }
                        } else if prepared.playback.is_some() || self.active_jump.enabled != prepared.fingerprint.jump.enabled
                            || self.active_jump.chord != prepared.fingerprint.jump.chord
                        {
                            return Err("The playback shortcut observer is unavailable.".into());
                        }
                    }
                    if let Some(edit) = &prepared.playback {
                        let latest = recheck()?;
                        let installed = playback_swap.as_ref().map_or(&edit.previous, |(_, installed)| installed);
                        if !self.owner.owns_combined_playback_edit(edit.edit.authority())
                            || !self.owner.playback_installation().is_some_and(|(_, live)| live == *installed)
                            || latest.hotkey != current.hotkey || !same_other_routes(&latest, current)
                            || self.reservations(&latest).map_err(|error| error.to_string())?.1 != prepared.fingerprint
                        {
                            return Err("Shortcut reservations changed during playback replacement.".into());
                        }
                    }
                    match self.owner.replace(
                        prepared.base_revision,
                        &mut prepared.candidate,
                        &mut prepared.fallback,
                        |claim| {
                            self.admission
                                .claim_if_unfenced(|| {
                                    self.visibility.claim_without_visibility_request(claim)
                                })
                                .flatten()
                        },
                    ) {
                        Ok(result) => Ok(result),
                        Err(error) => {
                            owner_error = Some(error);
                            Err("hotkey listener transition failed".into())
                        }
                    }
                });
                if !matches!(claim, Ok(Some(_))) && let Some((previous, installed)) = &playback_swap {
                    match replace_playback_installation(&self.owner, installed, &previous.routes) {
                        PlaybackReplacement::Applied(restored) if restored.routes == previous.routes => {
                            // A pending launcher press can yield this Apply. The inverse
                            // has its own generation, which must own any retry.
                            if let Some(edit) = &mut prepared.playback { edit.previous = restored; }
                        }
                        _ => owner_error = Some((false, "The prior playback shortcuts could not be restored.".into())),
                    }
                }
                if matches!(claim, Ok(None)) && let Some((false, detail)) = owner_error.as_ref() {
                    let _ = request.complete_restoration_unavailable(Error::RuntimeTransition(detail.clone()));
                    return;
                }
                if playback_fenced && !matches!(claim, Ok(Some(_))) && !matches!(owner_error, Some((false, _))) {
                    physical_paste_bridge().finish_source_publication();
                }
                if !matches!(claim, Ok(Some(_)) | Ok(None)) {
                    if let StockHandoff::Installed(previous) = std::mem::replace(&mut prepared.stock_handoff, StockHandoff::None) {
                        let failure = claim.as_ref().err().cloned().unwrap_or_else(|| "Shortcut replacement failed.".into());
                        let certain = owner_error.as_ref().is_none_or(|(restored, _)| *restored);
                        match self.owner.begin_related_restore(&previous) {
                            Ok((receipt, restored)) => {
                                prepared.stock_handoff = StockHandoff::Restoring { receipt, previous: restored, failure, certain };
                                self.prepared = Some(prepared);
                                self.deferred = Some(HotkeyRuntimeMessage::Apply(request));
                            }
                            Err(error) => {
                                let _ = request.complete_restoration_unavailable(Error::RuntimeTransition(format!("{failure}; shared shortcut restoration failed: {error}")));
                            }
                        }
                        return;
                    }
                }
                match claim {
                    Ok(None) => {
                        self.prepared = Some(prepared);
                        self.deferred = Some(HotkeyRuntimeMessage::Apply(request));
                    }
                    Ok(Some(generation)) if generation == prepared.generation => {
                        if let Some(edit) = &prepared.playback {
                            let expected = playback_swap.as_ref().map_or(&edit.previous, |(_, installed)| installed);
                            if self.owner.owns_combined_playback_edit(edit.edit.authority())
                                && self.owner.playback_installation().is_some_and(|(_, installed)| installed == *expected)
                            {
                                edit.edit.confirm(expected.clone());
                            }
                        }
                        self.applied = Some(prepared.id);
                        let applied = AppliedHotkeyReconfiguration {
                            request_id: prepared.id,
                            generation: HotkeyRuntimeGeneration(generation),
                        };
                        self.active_jump = prepared.fingerprint.jump;
                        self.publication = Some(JumpPublication {
                            values: self.active_jump.clone(), help: prepared.help,
                            launcher_display: prepared.hotkey_value, request, applied,
                            playback_settlement: playback_fenced.then(|| (
                                self.owner.clone(), self.root.clone(), self.settings_path.clone(), self.admission.clone(),
                            )),
                        });
                        if !playback_fenced {
                            let _ = settle_passive_policy(&self.owner, &self.root, &self.settings_path, &self.admission);
                        }
                    }
                    Ok(Some(_)) => {
                        let _ = request.complete_restoration_unavailable(Error::RuntimeTransition(
                            "unexpected active generation".into(),
                        ));
                    }
                    Err(error) => match owner_error {
                        Some((false, detail)) => {
                            let _ = request
                                .complete_restoration_unavailable(Error::RuntimeTransition(detail));
                        }
                        Some((true, detail)) => {
                            let _ = request.complete_restored(Error::RuntimeTransition(detail));
                        }
                        None => {
                            let _ = request.complete_restored(Error::RuntimeTransition(error));
                        }
                    },
                }
            }
            HotkeyRuntimeMessage::Cancel(mut request) => {
                if self.applied == Some(request.request_id()) {
                    request.defer_terminal();
                } else {
                    if self
                        .prepared
                        .as_ref()
                        .is_some_and(|prepared| prepared.id == request.request_id())
                    {
                        self.prepared = None;
                    }
                    let _ = request.complete_restored(Error::TransactionCancelled);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn prepared_apply_yields_to_installed_press_then_cancel_releases_directory() {
        use super::*;
        use multi_launcher::hotkey::reconfiguration::{
            HotkeyTerminalDisposition, install_main_runtime, prepare_hotkey_reconfiguration,
        };
        use multi_launcher::platform::app_data::AppDataRoot;

        let (_dir, path, _) = shortcut_transaction_fixture();
        let root = AppDataRoot::from_settings_path(std::path::Path::new(&path)).unwrap();
        let mut settings = Settings::read_current(&path).unwrap();
        settings.radial.enabled = false;
        settings.hotkey = Some("F3".into());
        let (routes, sequences, _) = read_route_reservations(&root, &settings).unwrap();
        let jump = JumpPreferences::from_settings(&settings);
        let (turn, trigger) = invocation::test_turn();
        let owner = turn.test_owner();
        let (wake, _wakes) = std::sync::mpsc::channel();
        let receiver = install_main_runtime(wake.clone()).unwrap();
        let mut ticket = prepare_hotkey_reconfiguration(settings.clone()).unwrap();
        let HotkeyRuntimeMessage::Prepare(request) = receiver.try_recv().unwrap().unwrap() else {
            panic!("expected Prepare");
        };
        let id = request.request_id();
        let generation = turn.generation() + 1;
        assert!(owner.mark_directory_pending(generation));
        // Only exercise the scheduler and rollback before listener replacement.
        // No native listener or global shortcut is installed by this fixture.
        let mut runtime = Runtime::new(
            owner.clone(), root, path, RootVisibility::new(),
            NativeWindow { identity: ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 } },
            Arc::new(RestartAdmission::default()), wake.clone(), jump.clone(),
        );
        runtime.prepared = Some(Prepared {
            _directory_pending: DirectoryPending { owner: owner.clone(), generation, wake },
            id, generation, base_revision: turn.generation(),
            fingerprint: RouteDependencies {
                stock: crate::HotkeyRouteDependencies::from_routes(&settings, &routes, &sequences),
                jump,
            },
            launcher: settings.hotkey(), hotkey_value: settings.hotkey.clone(),
            help: admit_quick_help_shortcut(None, settings.hotkey(),
                settings.experimental_jump_mode_enabled, settings.jump_mode_activation_chord),
            candidate: None, fallback: None, stock_handoff: StockHandoff::None, playback: None,
        });
        request.complete(Ok(PreparedHotkeyReconfiguration {
            request_id: id, generation: HotkeyRuntimeGeneration(generation), shared_invocation: false,
        })).unwrap();
        ticket.try_complete().unwrap().unwrap();
        let mut coordinator = Coordinator::new(receiver, runtime);
        ticket.apply(settings).unwrap();
        let mut applying = turn.clone();
        *trigger.open.lock().unwrap() = true;
        assert!(coordinator.stage_next(&mut applying));
        assert!(matches!(coordinator.claimed, Some(HotkeyRuntimeMessage::Apply(_))));
        assert!(applying.pending() && !applying.help_pending());
        coordinator.unclaim();
        assert!(applying.take() && !applying.pending());
        assert!(turn.pending(), "ordinary consumers remain fenced");
        ticket.cancel().unwrap();
        let mut cancelling = turn.clone();
        assert!(coordinator.stage_next(&mut cancelling));
        assert!(matches!(coordinator.claimed, Some(HotkeyRuntimeMessage::Cancel(_))));
        assert!(!cancelling.pending() && !cancelling.help_pending());
        assert!(coordinator.handle_claimed().is_none());
        assert!(matches!(ticket.try_terminal_disposition(),
            Some(Ok(HotkeyTerminalDisposition::ConfirmedNotAppliedOrRestored(Error::TransactionCancelled)))));
        assert_eq!(owner.directory_pending(), None);
        assert!(!turn.pending() && !turn.help_pending());
    }

    #[::core::prelude::v1::test]
    fn paste_membership_can_disable_with_stock_omitted_default_control() {
        use multi_launcher::platform::app_data::AppDataRoot;
        use multi_launcher::settings::{PluginMembershipRequest, PluginMembershipTarget};
        use super::invocation::PlaybackShortcut::Cancel;

        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let mut settings = Settings::default();
        settings.radial.enabled = false;
        settings.enabled_plugins = Some(["paste_sequence".to_owned(), "notes".to_owned()].into_iter().collect());
        // Stock omits a default playback control when another owner reserves it.
        settings.quit_hotkey = settings.paste_sequence.cancel_hotkey.clone();
        let (base, _, omissions) = super::read_route_reservations(&root, &settings).unwrap();
        assert!(omissions.iter().any(|omission| omission.action == crate::PasteSequenceHotkeyAction::Cancel));
        let help = super::admit_quick_help_shortcut(settings.help_hotkey.as_deref(), base.launcher,
            settings.experimental_jump_mode_enabled, settings.jump_mode_activation_chord).shortcut.map(|help| help.hotkey);
        let active = (1, base.launcher, help);
        let prior = super::membership_playback_routes(&root, &settings, active).unwrap();
        assert!(prior.iter().all(|route| route.shortcut != Cancel));
        let mut disabled = settings.clone();
        disabled.enabled_plugins.as_mut().unwrap().remove("paste_sequence");
        let next = super::membership_playback_routes(&root, &disabled, active).unwrap();
        assert!(next.is_empty());
        assert!(disabled.enabled_plugins.as_ref().unwrap().contains("notes"));
        assert_eq!(disabled.quit_hotkey, settings.quit_hotkey);
        assert_eq!(disabled.paste_sequence.cancel_hotkey, settings.paste_sequence.cancel_hotkey);

        let (_fixture, path, mut installed) = shortcut_transaction_fixture();
        installed.routes = prior;
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        let ack = Settings::save_plugin_membership_checked(&path, &baseline, PluginMembershipRequest {
            plugin: PluginMembershipTarget::PasteSequences, enabled: false, reviewed_all_to_explicit: true,
        }, || true).unwrap();
        let outcome = super::settle_paste_membership_routes(ack, &installed, &next, || true,
            |_| panic!("Successful disable must not roll back"), |expected, routes| {
                assert_eq!(expected, &installed);
                let mut effective = expected.clone();
                effective.generation.routes += 1;
                effective.routes = routes.to_vec();
                super::PlaybackReplacement::Applied(effective)
            });
        assert!(outcome.0.is_ok());
        assert!(outcome.1.unwrap().routes.is_empty());
    }

    #[test]
    fn paste_membership_route_settlement_compensates_and_fences_unknown_receipts() {
        use multi_launcher::settings::{PluginMembershipRequest, PluginMembershipTarget};
        let (_dir, path, previous) = shortcut_transaction_fixture();
        let baseline = Settings::plugin_membership_snapshot(&path).unwrap();
        let ack = Settings::save_plugin_membership_checked(&path, &baseline, PluginMembershipRequest {
            plugin: PluginMembershipTarget::PasteSequences, enabled: false, reviewed_all_to_explicit: true,
        }, || true).unwrap();
        let route = super::PlaybackShortcutRoute {
            shortcut: super::invocation::PlaybackShortcut::Next, hotkey: super::parse_hotkey("F13").unwrap(),
        };
        let mut installed = previous.clone();
        installed.routes = vec![route];
        let restored = std::cell::Cell::new(false);
        let outcome = super::settle_paste_membership_routes(ack.clone(), &previous, &[route], || true,
            |_| { restored.set(true); Ok(()) },
            |expected, routes| {
                assert_eq!(expected, &previous);
                assert_eq!(routes, &[route]);
                super::PlaybackReplacement::NotApplied("Rejected".into())
            });
        assert!(outcome.0.is_err());
        assert_eq!(outcome.1, Some(previous.clone()));
        assert!(restored.get());

        let current = std::cell::Cell::new(true);
        let restored = std::cell::Cell::new(false);
        let outcome = super::settle_paste_membership_routes(ack.clone(), &previous, &[route], || current.get(),
            |_| { restored.set(true); Ok(()) },
            |expected, routes| {
                if expected == &previous {
                    assert_eq!(routes, &[route]);
                    current.set(false);
                    super::PlaybackReplacement::Applied(installed.clone())
                } else {
                    assert_eq!(expected, &installed);
                    assert_eq!(routes, &previous.routes);
                    super::PlaybackReplacement::Applied(previous.clone())
                }
            });
        assert!(outcome.0.is_err());
        assert_eq!(outcome.1, Some(previous.clone()));
        assert!(restored.get());

        let outcome = super::settle_paste_membership_routes(ack.clone(), &previous, &[route], || true,
            |_| panic!("Unknown installation must remain fenced"),
            |_, _| super::PlaybackReplacement::Unknown("Lost receipt".into()));
        assert!(matches!(outcome.0, Err(multi_launcher::settings::PluginMembershipError::CommittedUnverified(_))));
        assert!(outcome.1.is_none());

        let outcome = super::settle_paste_membership_routes(ack.clone(), &previous, &[route], || false,
            |_| Err(multi_launcher::settings::PluginMembershipError::Conflict),
            |_, _| panic!("Stale reservations must not install"));
        assert!(matches!(outcome.0, Err(multi_launcher::settings::PluginMembershipError::CommittedUnverified(_))));
        assert!(outcome.1.is_none());

        let outcome = super::settle_paste_membership_routes(ack, &previous, &[route], || true,
            |_| panic!("Successful installation must not roll back"),
            |_, _| super::PlaybackReplacement::Applied(installed.clone()));
        assert!(outcome.0.is_ok());
        assert_eq!(outcome.1, Some(installed));
    }

    #[test]
    fn stock_shortcut_scope_allows_one_leaf_only() {
        use multi_launcher::settings::{Settings, StockShortcut};
        let current = Settings::default();
        for shortcut in [StockShortcut::Quit, StockShortcut::QuickHelp, StockShortcut::RecordingStop] {
            let mut candidate = current.clone();
            shortcut.apply(&mut candidate, Some("Ctrl+Shift+F10".into()));
            assert!(super::shortcut_only_candidate(&current, &candidate));
            candidate.hotkey = Some("F9".into());
            assert!(!super::shortcut_only_candidate(&current, &candidate));
        }
        let mut candidate = current.clone();
        candidate.quit_hotkey = Some("F8".into());
        candidate.recording_stop_hotkey = Some("F9".into());
        assert!(!super::shortcut_only_candidate(&current, &candidate));
    }
    #[test]
    fn settings_footer_route_mixed_scope_requires_the_named_shortcut_and_jump_only() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        std::fs::write(&path, br#"{"hotkey":"F2","help_hotkey":"F7","paste_sequence":{"next_hotkey":null,"cancel_hotkey":null}}"#).unwrap();
        let current = Settings::read_current(&path).unwrap();
        let rows = Settings::shortcut_edit_snapshots(&path).unwrap();
        let mut proposed = current.clone();
        proposed.jump_mode_hint_alphabet = multi_launcher::settings::HintAlphabet::parse("QWER").unwrap();
        assert!(!super::mixed_route_candidate(&current, &proposed, &rows[2]));
        proposed.help_hotkey = Some("Ctrl+F8".into());
        assert!(super::mixed_route_candidate(&current, &proposed, &rows[2]));
        assert!(!super::mixed_route_candidate(&current, &proposed, &rows[0]));
        assert!(!super::jump_only_candidate(&current, &proposed));
        assert!(!super::shortcut_only_candidate(&current, &proposed));
        proposed.hotkey = Some("Ctrl+F9".into());
        assert!(!super::mixed_route_candidate(&current, &proposed, &rows[2]));
        proposed.help_hotkey = current.help_hotkey.clone();
        assert!(super::mixed_route_candidate(&current, &proposed, &rows[0]));
        let mut stale = current.clone();
        stale.hotkey = Some("Ctrl+F6".into());
        assert!(!super::mixed_route_candidate(&stale, &proposed, &rows[0]));
        proposed.paste_sequence.next_hotkey = Some("Ctrl+F11".into());
        assert!(!super::mixed_route_candidate(&current, &proposed, &rows[0]));
        proposed.paste_sequence.next_hotkey = None;
        proposed.radial.enabled = !current.radial.enabled;
        assert!(!super::mixed_route_candidate(&current, &proposed, &rows[0]));
    }

    #[test]
    fn settings_footer_route_playback_adopts_only_exact_unchanged_reload_generations() {
        use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcutGeneration;
        let mut previous = super::PlaybackShortcutInstallation {
            generation: PlaybackShortcutGeneration { observer: 4, routes: 9 },
            routes: vec![super::PlaybackShortcutRoute {
                shortcut: super::invocation::PlaybackShortcut::Next,
                hotkey: super::parse_hotkey("Ctrl+F8").unwrap(),
            }],
        };
        let original = previous.clone();
        let mut next = previous.clone();
        next.generation.routes += 1;
        let mut wrong_observer = next.clone();
        wrong_observer.generation.observer += 1;
        let mut skipped = next.clone();
        skipped.generation.routes += 1;
        let mut lost_route = next.clone();
        lost_route.routes.clear();
        for invalid in [original.clone(), wrong_observer, skipped, lost_route] {
            assert!(!super::adopt_unchanged_reload(&mut previous, invalid));
            assert_eq!(previous, original);
        }
        assert!(super::adopt_unchanged_reload(&mut previous, next.clone()));
        assert_eq!(previous, next);
        assert!(!super::adopt_unchanged_reload(&mut previous, next.clone()));
        next.generation.routes += 1;
        assert!(super::adopt_unchanged_reload(&mut previous, next));
    }

    #[test]
    fn settings_footer_route_playback_scope_normalizes_only_the_checked_chords() {
        let mut current = Settings::default();
        current.paste_sequence.next_hotkey = None;
        current.paste_sequence.cancel_hotkey = None;
        current.help_hotkey = None;
        let before = super::playback_values(&current);
        let mut proposed = current.clone();
        proposed.help_hotkey = Some("Ctrl+F8".into());
        proposed.paste_sequence.next_hotkey = Some("Ctrl+F9".into());
        let after = super::playback_values(&proposed);
        assert!(!super::shortcut_only_candidate(&current, &proposed));
        let normalized = super::normalize_playback_edit(&current, &proposed, &before, &after).unwrap();
        assert!(super::shortcut_only_candidate(&current, &normalized));
        assert!(super::normalize_playback_edit(&current, &proposed, &after, &before).is_err());
        proposed.paste_sequence.cancel_hotkey = Some("Ctrl+F10".into());
        assert!(super::normalize_playback_edit(&current, &proposed, &before, &after).is_err());
        proposed.paste_sequence.cancel_hotkey = None;
        proposed.radial.enabled = !current.radial.enabled;
        let normalized = super::normalize_playback_edit(&current, &proposed, &before, &after).unwrap();
        assert!(!super::shortcut_only_candidate(&current, &normalized));
    }

    #[test]
    fn launcher_help_change_preserves_active_route() {
        let active = super::parse_hotkey("F8").unwrap();
        let other = super::parse_hotkey("F9").unwrap();
        assert!(super::launcher_changes_active_help(false, Some(active), None));
        assert!(super::launcher_changes_active_help(false, Some(active), Some(other)));
        assert!(!super::launcher_changes_active_help(false, Some(active), Some(active)));
        assert!(!super::launcher_changes_active_help(true, Some(active), None));
    }
    use super::{PhysicalPasteAvailability, SequenceStore, exact_launcher_leaf, launcher_only_candidate, passive_policy_sources, saved_bindings};
    use multi_launcher::paste_sequence::{HotkeyChord, PlaybackMode, SequenceDraft, Step, PASTE_SEQUENCES_FILE};
    use multi_launcher::settings::Settings;

    fn shortcut_transaction_fixture() -> (tempfile::TempDir, String, super::PlaybackShortcutInstallation) {
        use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcutGeneration;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json").to_string_lossy().into_owned();
        std::fs::write(&path, br#"{"paste_sequence":{"next_hotkey":null,"cancel_hotkey":null,"escape_cancel_enabled":true,"opaque":123456789012345678901}}"#).unwrap();
        let installation = super::PlaybackShortcutInstallation {
            generation: PlaybackShortcutGeneration { observer: 1, routes: 1 }, routes: Vec::new(),
        };
        (directory, path, installation)
    }

    fn fake_playback_route_validation(settings: &Settings) -> anyhow::Result<Vec<super::PlaybackShortcutRoute>> {
        use super::invocation::PlaybackShortcut::Next;
        Ok(settings.paste_sequence.next_hotkey.as_deref().map(|chord| super::PlaybackShortcutRoute {
            shortcut: Next, hotkey: super::parse_hotkey(chord).unwrap(),
        }).into_iter().collect())
    }

    #[test]
    fn saved_start_binding_set_and_clear_preserve_other_installed_routes() {
        use super::invocation::PlaybackShortcut::{Next, Start};
        use multi_launcher::platform::app_data::AppDataRoot;
        let (directory, path, mut previous) = shortcut_transaction_fixture();
        let root = AppDataRoot::from_settings_path(&path).unwrap();
        let mut settings = Settings::default();
        settings.radial.enabled = false;
        settings.help_hotkey = None;
        settings.paste_sequence.next_hotkey = Some("F15".into());
        settings.paste_sequence.cancel_hotkey = None;
        let store = SequenceStore::new(directory.path().join(PASTE_SEQUENCES_FILE));
        let mut snapshot = store.load().unwrap();
        let mut draft = SequenceDraft::new("First", vec![Step::LiteralText { text: "fixture".into() }]);
        draft.hotkey = Some(HotkeyChord::new("F13").unwrap());
        let id = snapshot.upsert(draft.clone()).unwrap();
        draft.name = "Second".into();
        draft.hotkey = Some(HotkeyChord::new("F14").unwrap());
        let sibling = snapshot.upsert(draft).unwrap();
        store.commit(&mut snapshot).unwrap();
        let route = |shortcut, chord| super::PlaybackShortcutRoute { shortcut, hotkey: super::parse_hotkey(chord).unwrap() };
        let others = [route(Next, "F15"), route(Start(sibling), "F14")];
        previous.routes = [others.as_slice(), &[route(Start(id), "F13")]].concat();
        for desired in [Some("Ctrl+F10"), None] {
            let mut expected = others.to_vec();
            if let Some(chord) = desired { expected.push(route(Start(id), chord)); }
            let (saved, result) = super::saved_start_binding_transaction(&store, snapshot, id,
                super::SavedStartEdit::Set(desired.map(|chord| HotkeyChord::new(chord).unwrap())), &previous,
                |candidate| super::saved_start_routes(&root, &settings, (1, settings.hotkey(), None), &previous, candidate, id),
                || Ok(()), |prior, routes| {
                    assert_eq!(*prior, previous);
                    assert_eq!(routes, expected);
                    let mut installed = prior.clone();
                    installed.routes = routes.to_vec();
                    super::PlaybackReplacement::Applied(installed)
                });
            result.unwrap();
            assert_eq!(store.load().unwrap().sequence(id).unwrap().hotkey.as_ref().map(HotkeyChord::as_str), desired);
            previous.routes = expected;
            snapshot = saved;
        }
        let (saved, result) = super::saved_start_binding_transaction(&store, snapshot, sibling,
            super::SavedStartEdit::Remove, &previous,
            |candidate| super::saved_start_routes(&root, &settings, (1, settings.hotkey(), None), &previous, candidate, sibling),
            || Ok(()), |prior, routes| {
                assert_eq!(routes, &others[..1]);
                assert!(store.load().unwrap().sequence(sibling).is_none());
                let mut installed = prior.clone();
                installed.routes = routes.to_vec();
                super::PlaybackReplacement::Applied(installed)
            });
        result.unwrap();
        assert!(saved.sequence(sibling).is_none());
        assert!(saved.sequence(id).is_some());
    }

    #[test]
    fn saved_start_binding_inverse_preserves_saved_content_and_requires_exact_revision() {
        for (concurrent_edit, lost_receipt) in [(false, false), (true, false), (false, true)] {
            let (directory, _, previous) = shortcut_transaction_fixture();
            let store = SequenceStore::new(directory.path().join(PASTE_SEQUENCES_FILE));
            let mut content = store.load().unwrap();
            let mut draft = SequenceDraft::new("Edited content", vec![Step::LiteralText { text: "fixture".into() }]);
            draft.hotkey = Some(HotkeyChord::new("F13").unwrap());
            let id = content.upsert(draft).unwrap();
            store.commit(&mut content).unwrap();
            let content_revision = content.revision();
            let (settled, result) = super::saved_start_binding_transaction(&store, content, id,
                super::SavedStartEdit::Set(Some(HotkeyChord::new("Ctrl+F10").unwrap())), &previous, |_| Ok(Vec::new()),
                || {
                    let prior = store.load().unwrap();
                    assert_eq!(prior.sequence(id).unwrap().name, "Edited content");
                    assert_eq!(prior.sequence(id).unwrap().hotkey.as_ref().unwrap().as_str(), "F13");
                    Ok(())
                }, |_, _| {
                    if concurrent_edit {
                        let mut sibling = store.load().unwrap();
                        sibling.upsert(SequenceDraft::new("Concurrent sibling", vec![Step::LiteralText { text: "fixture".into() }])).unwrap();
                        store.commit(&mut sibling).unwrap();
                    }
                    if lost_receipt { super::PlaybackReplacement::Unknown("lost receipt".into()) }
                    else { super::PlaybackReplacement::NotApplied("refused".into()) }
                });
            let uncertain = concurrent_edit || lost_receipt;
            assert_eq!(result.unwrap_err().uncertain, uncertain);
            let canonical = store.load().unwrap();
            let sequence = canonical.sequence(id).unwrap();
            assert_eq!(sequence.name, "Edited content");
            assert_eq!(sequence.hotkey.as_ref().unwrap().as_str(), if uncertain { "Ctrl+F10" } else { "F13" });
            assert_eq!(canonical.saved_sequence_catalog().sequences.len(), if concurrent_edit { 2 } else { 1 });
            assert_eq!(settled.revision(), content_revision + if uncertain { 1 } else { 2 });
        }
    }

    #[test]
    fn bound_saved_remove_requires_revision_and_only_rolls_back_confirmed_no_apply() {
        for (stale, lost_receipt) in [(true, false), (false, false), (false, true)] {
            let (directory, _, previous) = shortcut_transaction_fixture();
            let store = SequenceStore::new(directory.path().join(PASTE_SEQUENCES_FILE));
            let mut before = store.load().unwrap();
            let mut draft = SequenceDraft::new("Bound", vec![Step::LiteralText { text: "fixture".into() }]);
            draft.hotkey = Some(HotkeyChord::new("F13").unwrap());
            let id = before.upsert(draft).unwrap();
            store.commit(&mut before).unwrap();
            if stale {
                let mut newer = before.clone();
                newer.upsert(SequenceDraft::new("Sibling", vec![Step::LiteralText { text: "fixture".into() }])).unwrap();
                store.commit(&mut newer).unwrap();
            }
            let (settled, result) = super::saved_start_binding_transaction(&store, before, id,
                super::SavedStartEdit::Remove, &previous, |_| Ok(Vec::new()), || Ok(()), |_, _| {
                    assert!(!stale);
                    assert!(store.load().unwrap().sequence(id).is_none());
                    if lost_receipt { super::PlaybackReplacement::Unknown("lost receipt".into()) }
                    else { super::PlaybackReplacement::NotApplied("refused".into()) }
                });
            assert_eq!(result.unwrap_err().uncertain, lost_receipt);
            assert_eq!(settled.sequence(id).is_none(), lost_receipt);
            let canonical = store.load().unwrap();
            assert_eq!(canonical.sequence(id).is_none(), lost_receipt);
            assert_eq!(canonical.sequences().len(), if stale { 2 } else if lost_receipt { 0 } else { 1 });
        }
    }

    #[test]
    fn settings_footer_playback_mixed_install_refusal_and_restoration_require_exact_receipts() {
        use super::{PlaybackReplacement, ScopedSettingsError};
        use multi_launcher::settings::{ScopedSetting, ScopedSettingChange, ScopedSettingValue};
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        enum Case { Apply, Refuse, Lost, WrongGeneration, Restore, LostRestore, Concurrent, SavedStart }
        use Case::*;
        for case in [Apply, Refuse, Lost, WrongGeneration, Restore, LostRestore, Concurrent, SavedStart] {
            let (directory, path, mut previous) = shortcut_transaction_fixture();
            if case == SavedStart {
                let store = SequenceStore::new(directory.path().join(PASTE_SEQUENCES_FILE));
                let mut sequences = store.load().unwrap();
                let id = sequences.upsert(SequenceDraft::new("Saved", vec![Step::LiteralText { text: "fixture".into() }])).unwrap();
                previous.routes.push(super::PlaybackShortcutRoute {
                    shortcut: super::invocation::PlaybackShortcut::Start(id),
                    hotkey: super::parse_hotkey("F13").unwrap(),
                });
            }
            let original = std::fs::read(&path).unwrap();
            let before = Settings::playback_chord_snapshot(&path).unwrap();
            let after = before.replacement([Some("F13".into()), None]).unwrap();
            let change = ScopedSettingChange {
                field: ScopedSetting::PasteSequencesEscapeCancelEnabled,
                baseline: ScopedSettingValue::Bool(true), desired: ScopedSettingValue::Bool(false),
            };
            let prepared = Settings::prepare_main_playback(std::path::Path::new(&path), &[change], None, None, &before, &after).unwrap();
            let workers = multi_launcher::SettingsSaveWorkerRegistry::default();
            let prior = previous.clone();
            let worker_path = path.clone();
            let (receiver, token) = workers.begin_main_playback_save(move |token| {
                let swapped = std::cell::Cell::new(false);
                let fenced = std::cell::Cell::new(false);
                super::main_playback_transaction(prepared, token, &prior,
                    fake_playback_route_validation,
                    || !swapped.get() || !matches!(case, Restore | LostRestore),
                    || fenced.set(true),
                    |from, routes| {
                        assert!(fenced.get());
                        let restoring = swapped.replace(true);
                        if restoring {
                            assert!(matches!(case, Restore | LostRestore));
                            assert_eq!(from.generation.routes, prior.generation.routes + 1);
                            assert_eq!(routes, prior.routes);
                            if case == LostRestore { return PlaybackReplacement::Unknown("Lost restore".into()); }
                        } else {
                            assert_eq!(from, &prior);
                            let stored = Settings::read_current(&worker_path).unwrap();
                            assert_eq!(stored.paste_sequence.next_hotkey.as_deref(), Some("F13"));
                            assert!(!stored.paste_sequence.escape_cancel_enabled);
                            match case {
                                SavedStart => panic!("must not retire a saved Start"),
                                Refuse => return PlaybackReplacement::NotApplied("Rejected".into()),
                                Lost => return PlaybackReplacement::Unknown("Lost".into()),
                                Concurrent => {
                                    std::fs::write(&worker_path, b"{}").unwrap();
                                    return PlaybackReplacement::NotApplied("Rejected".into());
                                }
                                _ => {}
                            }
                        }
                        let mut installed = from.clone();
                        if case != WrongGeneration { installed.generation.routes += 1; }
                        installed.routes = routes.to_vec();
                        PlaybackReplacement::Applied(installed)
                    })
            }).unwrap();
            let (result, effective) = receiver.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
            workers.acknowledge_boolean_preference_save(token.id());
            match case {
                Apply => {
                    let (ack, actual) = result.unwrap();
                    assert_eq!(actual, after);
                    assert_eq!(ack.scoped.values, [(ScopedSetting::PasteSequencesEscapeCancelEnabled, ScopedSettingValue::Bool(false))]);
                    assert_eq!(effective.unwrap().generation.routes, previous.generation.routes + 1);
                }
                Refuse | Restore | SavedStart => {
                    assert!(matches!(result, Err(ScopedSettingsError::Store(_))), "{case:?}");
                    let installation = effective.unwrap();
                    assert_eq!(installation.routes, previous.routes);
                    assert_eq!(installation.generation.routes, previous.generation.routes + if case == Restore { 2 } else { 0 });
                    assert_eq!(std::fs::read(&path).unwrap(), original);
                }
                Lost | LostRestore | WrongGeneration | Concurrent => {
                    assert!(matches!(result, Err(ScopedSettingsError::CommittedUnverified(_))), "{case:?}");
                    assert!(effective.is_none());
                    if case == Concurrent {
                        assert_eq!(std::fs::read(&path).unwrap(), b"{}");
                    } else {
                        assert_eq!(Settings::playback_chord_snapshot(&path).unwrap(), after);
                    }
                }
            }
        }
    }

    #[test]
    fn playback_shortcut_transaction_requires_current_baseline_and_exact_native_adoption() {
        let (_directory, path, previous) = shortcut_transaction_fixture();
        let desired = [Some("F13".into()), None];
        let fenced = std::cell::Cell::new(false);
        let (_, opened) = Settings::read_current_with_playback_chords(&path).unwrap();
        let opened = opened.unwrap();
        let (result, installation) = super::playback_chord_transaction(&path, &opened, desired.clone(), &previous,
            fake_playback_route_validation, || true, || fenced.set(true), |prior, routes| {
                assert!(fenced.get());
                assert_eq!(Settings::playback_chord_snapshot(&path).unwrap().chords, desired);
                let mut installed = prior.clone();
                installed.generation.routes += 1;
                installed.routes = routes.to_vec();
                super::PlaybackReplacement::Applied(installed)
            });
        let result = result.unwrap();
        assert_eq!(installation.unwrap().generation.routes, previous.generation.routes + 1);
        assert_eq!(result.chords, desired);
        let edited = std::fs::read_to_string(&path).unwrap().replace(r#""F13""#, r#""\u004613""#);
        std::fs::write(&path, edited).unwrap();
        assert_eq!(Settings::playback_chord_snapshot(&path).unwrap().chords, result.chords);
        let stale = super::playback_chord_transaction(&path, &result, [None, None], &previous,
            fake_playback_route_validation, || true, || panic!("stale raw edit cannot fence"), |_, _| panic!("stale raw edit cannot install"));
        assert!(stale.0.is_err_and(|error| !error.uncertain));
        assert_eq!(stale.1, Some(previous));
    }

    #[test]
    fn playback_shortcut_inverse_preserves_new_sibling_and_lost_receipt_keeps_candidate() {
        use multi_launcher::settings::{ScopedSetting, ScopedSettingChange, ScopedSettingValue};
        let (_directory, path, previous) = shortcut_transaction_fixture();
        let desired = [Some("F13".into()), None];
        let opened = Settings::playback_chord_snapshot(&path).unwrap();
        let refused = super::playback_chord_transaction(&path, &opened, desired.clone(), &previous,
            fake_playback_route_validation, || true, || {}, |_, _| {
                Settings::save_scoped_preferences_checked(&path, &[ScopedSettingChange {
                    field: ScopedSetting::PasteSequencesEscapeCancelEnabled,
                    baseline: ScopedSettingValue::Bool(true), desired: ScopedSettingValue::Bool(false),
                }]).unwrap();
                super::PlaybackReplacement::NotApplied("Confirmed refusal".into())
            });
        assert!(refused.0.is_err_and(|error| !error.uncertain));
        assert_eq!(refused.1.as_ref(), Some(&previous));
        assert_eq!(Settings::playback_chord_snapshot(&path).unwrap().chords, [None, None]);
        assert!(!Settings::read_current(&path).unwrap().paste_sequence.escape_cancel_enabled);
        assert!(std::fs::read_to_string(&path).unwrap().contains("123456789012345678901"));
        let lost = super::playback_chord_transaction(&path, &opened, desired.clone(), &previous,
            fake_playback_route_validation, || true, || {}, |_, _| super::PlaybackReplacement::Unknown("Lost receipt.".into()));
        assert!(lost.0.is_err_and(|error| error.uncertain && error.message.contains("Restart")));
        assert!(lost.1.is_none());
        assert_eq!(Settings::playback_chord_snapshot(&path).unwrap().chords, desired);
    }

    #[test]
    fn playback_shortcut_restore_returns_only_the_confirmed_effective_generation() {
        for restore_confirmed in [true, false] {
            let (_directory, path, previous) = shortcut_transaction_fixture();
            let opened = Settings::playback_chord_snapshot(&path).unwrap();
            let desired = [Some("F13".into()), None];
            let replaced = std::cell::Cell::new(false);
            let (result, installation) = super::playback_chord_transaction(
                &path, &opened, desired.clone(), &previous,
                |settings| if replaced.get() { Ok(Vec::new()) } else { fake_playback_route_validation(settings) },
                || true, || {},
                |from, routes| {
                    let restoring = replaced.replace(true);
                    if restoring {
                        assert_eq!(from.generation.routes, previous.generation.routes + 1);
                        assert_eq!(routes, previous.routes.as_slice());
                        if !restore_confirmed {
                            return super::PlaybackReplacement::Unknown("Unacknowledged restore".into());
                        }
                    }
                    let mut installed = from.clone();
                    installed.generation.routes += 1;
                    installed.routes = routes.to_vec();
                    super::PlaybackReplacement::Applied(installed)
                },
            );
            assert!(result.is_err_and(|error| error.uncertain != restore_confirmed));
            let stored = Settings::playback_chord_snapshot(&path).unwrap().chords;
            if restore_confirmed {
                let installed = installation.unwrap();
                assert_eq!(installed.generation.routes, previous.generation.routes + 2);
                assert_eq!(installed.routes, previous.routes);
                assert_eq!(stored, opened.chords);
            } else {
                assert!(installation.is_none());
                assert_eq!(stored, desired);
            }
        }
    }

    #[test]
    fn recorder_shortcut_respects_launcher_and_saved_sequence_reservations() {
        use multi_launcher::mkmacro::{MkHotkey, MkKey};
        let mut settings = Settings::default();
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        let reserved = [
            ("launcher".to_owned(), "F2".to_owned()),
            ("Paste Sequence 7".to_owned(), "Ctrl+K".to_owned()),
        ];
        let mut chord = MkHotkey { key: MkKey::Function(2), modifiers: vec![MkKey::Shift] };
        assert!(super::check_recorder_reservations(&settings, &chord, &reserved).unwrap_err().contains("launcher"));
        chord.key = MkKey::Character("K".into());
        assert!(super::check_recorder_reservations(&settings, &chord, &reserved).unwrap_err().contains("Paste Sequence"));
        chord.key = MkKey::Function(9);
        assert!(super::check_recorder_reservations(&settings, &chord, &reserved).is_ok());
    }

    #[::core::prelude::v1::test]
    fn startup_reserves_the_migrated_document_without_reloading_a_different_snapshot() {
        use multi_launcher::platform::app_data::AppDataRoot;
        use multi_launcher::radial::model::{TriggerDefinition, TriggerId, TriggerScope};
        let directory = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut settings = Settings::default();
        settings.radial.enabled = true;
        settings.enabled_plugins = Some(["paste_sequence".to_owned()].into_iter().collect());
        let mut document = crate::RadialDocument::starter();
        let original = super::startup_sequences(&root, &settings, &document, true).unwrap();
        assert!(original.iter().any(|route| route.action == crate::PasteSequenceHotkeyAction::Cancel));
        document.custom_triggers.push(TriggerDefinition {
            id: TriggerId::new("migrated-end"),
            chord: "Alt+End".into(),
            menu_id: document.default_menu_id.clone(),
            scope: TriggerScope::Global,
        });
        let routes = super::startup_sequences(&root, &settings, &document, true).unwrap();
        assert!(routes.iter().all(|route| route.action != crate::PasteSequenceHotkeyAction::Cancel));
        let playback = super::supported_playback_routes(&routes, &settings);
        assert!(playback.iter().all(|(shortcut, _)| *shortcut != super::invocation::PlaybackShortcut::Cancel));
        assert!(super::startup_sequences(&root, &settings, &document, false).is_err());
        settings.radial.enabled = false;
        let passive = super::startup_sequences(&root, &settings, &document, false).unwrap();
        assert!(passive.iter().any(|route| route.action == crate::PasteSequenceHotkeyAction::Cancel));
    }

    #[test]
    fn stock_default_playback_controls_are_startup_observer_candidates() {
        use super::invocation::PlaybackShortcut::{Cancel, Next};
        use multi_launcher::platform::app_data::AppDataRoot;

        let directory = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut settings = Settings::default();
        settings.radial.enabled = false;
        settings.enabled_plugins = Some(["paste_sequence".to_owned()].into_iter().collect());
        let preferences = multi_launcher::settings::PasteSequencePreferences::default();
        let next = super::parse_hotkey(preferences.next_hotkey.as_deref().unwrap()).unwrap();
        let cancel = super::parse_hotkey(preferences.cancel_hotkey.as_deref().unwrap()).unwrap();
        assert_eq!(super::startup_playback_candidates(&root, &settings).unwrap(), [(Next, next), (Cancel, cancel)]);
    }

    #[test]
    fn startup_playback_candidates_reserve_saved_start_and_exclude_physical_paste_overlap() {
        use super::invocation::PlaybackShortcut::{Cancel, Next, Start};
        use multi_launcher::platform::app_data::AppDataRoot;
        let directory = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut settings = Settings::default();
        settings.radial.enabled = false;
        settings.enabled_plugins = Some(["paste_sequence".to_owned()].into_iter().collect());
        settings.paste_sequence.next_hotkey = Some("Ctrl+Alt+F10".into());
        settings.paste_sequence.cancel_hotkey = Some("Ctrl+Alt+F11".into());
        let routes = super::startup_playback_candidates(&root, &settings).unwrap();
        assert_eq!(routes, [(Next, super::parse_hotkey("Ctrl+Alt+F10").unwrap()), (Cancel, super::parse_hotkey("Ctrl+Alt+F11").unwrap())]);

        let store = SequenceStore::new(root.path().join(PASTE_SEQUENCES_FILE));
        let mut snapshot = store.load().unwrap();
        let id = snapshot.upsert(SequenceDraft {
            id: None, name: "Saved reservation".into(), hotkey: Some(HotkeyChord::new("Ctrl+Alt+F10").unwrap()),
            mode: PlaybackMode::ManualAdvance, delay_ms: 0, steps: vec![Step::LiteralText { text: "fixture".into() }],
        }).unwrap();
        store.commit(&mut snapshot).unwrap();
        assert!(super::startup_playback_candidates(&root, &settings).is_err());
        settings.paste_sequence.next_hotkey = Some("F13".into());
        let routes = super::startup_playback_candidates(&root, &settings).unwrap();
        let saved_start = (Start(id), super::parse_hotkey("Ctrl+Alt+F10").unwrap());
        assert_eq!(routes, [saved_start, (Next, super::parse_hotkey("F13").unwrap()), (Cancel, super::parse_hotkey("Ctrl+Alt+F11").unwrap())]);
        settings.paste_sequence.next_hotkey = Some("Ctrl+V".into());
        let routes = super::startup_playback_candidates(&root, &settings).unwrap();
        assert_eq!(routes, [saved_start, (Cancel, super::parse_hotkey("Ctrl+Alt+F11").unwrap())]);
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        assert_eq!(super::startup_playback_candidates(&root, &settings).unwrap(), [saved_start]);
        let mut changed = SequenceDraft::from_sequence(snapshot.sequence(id).unwrap());
        changed.hotkey = Some(HotkeyChord::new("Ctrl+V").unwrap());
        snapshot.upsert(changed).unwrap();
        store.commit(&mut snapshot).unwrap();
        assert!(super::startup_playback_candidates(&root, &settings).unwrap().is_empty());
    }

    #[test]
    fn playback_chord_edit_preserves_matching_installed_saved_start_routes() {
        use super::invocation::PlaybackShortcut::{Next, Start};
        use multi_launcher::platform::app_data::AppDataRoot;
        use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::{
            PlaybackShortcutGeneration, PlaybackShortcutInstallation, PlaybackShortcutRoute,
        };
        let directory = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(directory.path().join("settings.json")).unwrap();
        let mut settings = Settings::default();
        settings.radial.enabled = false;
        settings.help_hotkey = None;
        settings.paste_sequence.next_hotkey = Some("F15".into());
        settings.paste_sequence.cancel_hotkey = None;
        let store = SequenceStore::new(root.path().join(PASTE_SEQUENCES_FILE));
        let mut snapshot = store.load().unwrap();
        let mut draft = SequenceDraft::new("Saved binding", vec![Step::LiteralText { text: "fixture".into() }]);
        draft.hotkey = Some(HotkeyChord::new("F13").unwrap());
        let id = snapshot.upsert(draft.clone()).unwrap();
        draft.name = "Another saved binding".into();
        draft.hotkey = Some(HotkeyChord::new("F14").unwrap());
        let other = snapshot.upsert(draft).unwrap();
        store.commit(&mut snapshot).unwrap();

        let matched = PlaybackShortcutRoute { shortcut: Start(id), hotkey: super::parse_hotkey("F13").unwrap() };
        let stale = PlaybackShortcutRoute { shortcut: Start(other), hotkey: super::parse_hotkey("F16").unwrap() };
        let previous = PlaybackShortcutInstallation {
            generation: PlaybackShortcutGeneration { observer: 1, routes: 2 },
            routes: vec![matched, stale],
        };
        let active = (1, settings.hotkey(), None);
        assert_eq!(super::validated_playback_edit(&root, &settings, active, &previous).unwrap(),
            [matched, PlaybackShortcutRoute { shortcut: Next, hotkey: super::parse_hotkey("F15").unwrap() }]);
    }

    #[test]
    fn passive_policy_uses_stock_conflicts_and_requires_bounded_sources() {
        let mut settings = Settings::default();
        settings.radial.enabled = false;
        settings.enabled_plugins = Some(["paste_sequence".to_owned()].into_iter().collect());
        settings.paste_sequence.next_hotkey = None;
        settings.paste_sequence.cancel_hotkey = None;
        assert_eq!(
            passive_policy_sources(&settings, Vec::new()).unwrap().availability,
            PhysicalPasteAvailability::Available,
        );
        settings.hotkey = Some("Ctrl+V".into());
        assert_eq!(
            passive_policy_sources(&settings, Vec::new()).unwrap().availability,
            PhysicalPasteAvailability::Conflict { owner: "launcher toggle".into() },
        );
        settings.hotkey = Some("F2".into());
        let directory = tempfile::tempdir().unwrap();
        let store = SequenceStore::new(directory.path().join(PASTE_SEQUENCES_FILE));
        let mut snapshot = store.load().unwrap();
        let id = snapshot.upsert(SequenceDraft {
            id: None,
            name: "Saved start fixture".into(),
            hotkey: Some(HotkeyChord::new("Ctrl+V").unwrap()),
            mode: PlaybackMode::Automatic,
            delay_ms: 0,
            steps: vec![Step::LiteralText { text: "fixture".into() }],
        }).unwrap();
        store.commit(&mut snapshot).unwrap();
        let bindings = saved_bindings(directory.path(), &settings).unwrap();
        assert_eq!(
            passive_policy_sources(&settings, bindings).unwrap().availability,
            PhysicalPasteAvailability::Conflict { owner: format!("Paste Sequence {}", id.get()) },
        );
        settings.enabled_plugins = None;
        assert_eq!(passive_policy_sources(&settings, Vec::new()).err(), Some("unfenced configured sources"));
        settings.enabled_plugins = Some(["MultiManager".to_owned()].into_iter().collect());
        assert_eq!(passive_policy_sources(&settings, Vec::new()).err(), Some("unfenced configured sources"));
    }

    #[test]
    fn jump_preferences_scope_preserves_launcher_and_rejects_sibling_route_changes() {
        let mut baseline = Settings::default();
        baseline.paste_sequence.next_hotkey = None;
        baseline.paste_sequence.cancel_hotkey = None;
        let mut candidate = baseline.clone();
        candidate.jump_mode_hint_alphabet = multi_launcher::settings::HintAlphabet::parse("QWER").unwrap();
        assert!(!launcher_only_candidate(&baseline, &candidate));
        assert!(super::jump_only_candidate(&baseline, &candidate));
        candidate.hotkey = Some("Ctrl+F8".into());
        assert!(!super::jump_only_candidate(&baseline, &candidate));
        candidate.hotkey = baseline.hotkey.clone();
        candidate.paste_sequence.next_hotkey = Some("Ctrl+F9".into());
        assert!(!super::jump_only_candidate(&baseline, &candidate));
    }

    #[test]
    fn launcher_candidate_rejects_other_route_changes() {
        let mut baseline = Settings::default();
        baseline.paste_sequence.next_hotkey = None;
        baseline.paste_sequence.cancel_hotkey = None;
        let mut candidate = baseline.clone();
        candidate.hotkey = Some("Ctrl+F8".into());
        assert!(launcher_only_candidate(&baseline, &candidate));
        candidate.clear_query_after_run = !baseline.clear_query_after_run;
        assert!(launcher_only_candidate(&baseline, &candidate));
        candidate.help_hotkey = Some("F9".into());
        assert!(!launcher_only_candidate(&baseline, &candidate));
    }

    #[test]
    fn apply_requires_exact_prepared_launcher_scalar() {
        let prepared = Some("F2".to_owned());
        assert!(exact_launcher_leaf(&prepared, &prepared, &prepared));
        assert!(!exact_launcher_leaf(
            &prepared,
            &Some("f2".into()),
            &prepared
        ));
        assert!(!exact_launcher_leaf(&prepared, &prepared, &None));
    }
}
