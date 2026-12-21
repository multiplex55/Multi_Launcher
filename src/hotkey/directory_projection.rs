use crate::hotkey::launcher_invocation::{PasteSequenceHotkeyAction, RelatedBinding};
use crate::hotkey::{Hotkey, parse_hotkey};
use crate::mkmacro::MkMacroDocument;
use crate::paste_sequence::{
    PasteSequenceHotkeyRoute, SequenceRoutePresentation, SequenceSnapshot,
};
use crate::radial::model::RadialDocument;
use crate::screen_draw::ScreenDrawSettings;
use crate::settings::Settings;

#[derive(Clone, Debug)]
pub struct PasteSequenceRouteOmission {
    pub action: PasteSequenceHotkeyAction,
    pub reason: String,
}

fn candidate_runtime_state(
    chord: &str,
    generation: u64,
    route_pending: bool,
) -> (
    crate::hotkey::directory::CandidateState,
    Option<crate::hotkey::directory::Reason>,
) {
    use crate::hotkey::directory::{CandidateState, Reason};
    if parse_hotkey(chord).is_none() {
        (CandidateState::Invalid, Some(Reason::InvalidChord))
    } else if route_pending {
        (CandidateState::Pending { generation }, None)
    } else {
        (CandidateState::Configured, None)
    }
}

fn exact_legacy_trigger_active(active_triggers: &[Hotkey], chord: &str) -> bool {
    parse_hotkey(chord).is_some_and(|candidate| active_triggers.contains(&candidate))
}

pub struct DirectoryProjectionInputs<'a> {
    pub settings: &'a Settings,
    pub configured_recording_stop_hotkey: Option<&'a str>,
    pub radial_document: &'a RadialDocument,
    pub sequence_snapshot: Option<&'a SequenceSnapshot>,
    pub sequence_routes: &'a [PasteSequenceHotkeyRoute],
    pub sequence_presentation: Option<&'a SequenceRoutePresentation>,
    pub sequence_omissions: &'a [PasteSequenceRouteOmission],
    pub macro_document: Option<&'a MkMacroDocument>,
    pub macro_revision: u64,
    pub active_legacy_triggers: &'a [Hotkey],
    pub active_legacy_recording_stop: Option<Hotkey>,
    pub runtime_route_current: bool,
    pub applied_launcher_hotkey: Option<Hotkey>,
    pub runtime_related_bindings: &'a [RelatedBinding],
    pub playback_bindings: &'a [RelatedBinding],
    pub playback_generation: Option<u64>,
    pub runtime_generation: u64,
    pub sequence_runtime_acknowledged: bool,
    pub route_pending: bool,
    pub source_publication_revision: u64,
    pub macro_reservations: &'a [(String, String)],
    pub runtime_receipts: Option<&'a DirectoryRuntimeReceipts<'a>>,
}

/// Additional owner-confirmed routes. The legacy publisher can omit this
/// evidence and retain its existing projection.
#[derive(Default)]
pub struct DirectoryRuntimeReceipts<'a> {
    pub screen_draw: &'a [AppliedRouteReceipt],
    pub radial_generation: Option<u64>,
    pub radial_items: &'a [crate::radial::item_input::ItemInputBinding],
    pub radial_direct: &'a [RelatedBinding],
    pub macros: &'a [crate::mkmacro::hotkeys::MacroHotkeyReceipt],
}

use crate::hotkey::directory::AppliedRouteReceipt;

fn directory_source_snapshot(
    source: crate::hotkey::directory::Source,
    revision: u64,
    candidates: Vec<crate::hotkey::directory::Candidate>,
    receipts: Vec<crate::hotkey::directory::AppliedRouteReceipt>,
    pending_generation: Option<u64>,
) -> crate::hotkey::directory::SourceSnapshot {
    let snapshot =
        crate::hotkey::directory::SourceSnapshot::new(source, revision, candidates, receipts);
    match pending_generation {
        Some(generation) => snapshot.with_pending_generation(generation),
        None => snapshot,
    }
}

pub fn project_directory_sources(
    inputs: DirectoryProjectionInputs<'_>,
) -> Vec<crate::hotkey::directory::SourceSnapshot> {
    let DirectoryProjectionInputs {
        settings,
        configured_recording_stop_hotkey,
        radial_document,
        sequence_snapshot,
        sequence_routes,
        sequence_presentation,
        sequence_omissions,
        macro_document,
        macro_revision,
        active_legacy_triggers,
        active_legacy_recording_stop,
        runtime_route_current,
        applied_launcher_hotkey,
        runtime_related_bindings,
        playback_bindings,
        playback_generation,
        macro_reservations,
        runtime_receipts,
        runtime_generation,
        sequence_runtime_acknowledged,
        route_pending,
        source_publication_revision,
    } = inputs;
    use crate::hotkey::directory::{
        AppliedRouteReceipt, Candidate, CandidateState, EditDestination, EntryId,
        MacroRecorderSetting, MainSetting, Owner, PasteSetting, Reason, RouteKind, Scope, Source,
        SourceSnapshot,
    };
    use crate::hotkey::launcher_invocation::RelatedAction;
    use crate::paste_sequence::SequenceShortcutPresentation;
    let runtime_route_current = runtime_route_current && !route_pending;
    let shared_route_current =
        runtime_route_current && settings.radial.enabled && settings.radial.shared_tap_hold;
    let runtime_related_bindings = if runtime_route_current {
        runtime_related_bindings
    } else {
        &[]
    };
    let shared_related_bindings = if shared_route_current {
        runtime_related_bindings
    } else {
        &[]
    };

    let receipt = |id: &str, chord: &str, source_revision: u64| AppliedRouteReceipt {
        id: crate::hotkey::directory::EntryId::new(id),
        chord: chord.into(),
        source_revision,
        generation: runtime_generation,
    };

    let mut main_candidates = Vec::new();
    let mut main_receipts = Vec::new();
    for (id, action, configured, setting) in [
        (
            "main.launcher",
            "Toggle launcher",
            Some(settings.hotkey.as_deref().unwrap_or("F2")),
            MainSetting::Launcher,
        ),
        (
            "main.quit",
            "Quit launcher",
            settings.quit_hotkey.as_deref(),
            MainSetting::Quit,
        ),
        (
            "main.help",
            "Open launcher help",
            settings.help_hotkey.as_deref(),
            MainSetting::Help,
        ),
        (
            "main.recording_stop",
            "Stop and save recording",
            configured_recording_stop_hotkey.or(settings.recording_stop_hotkey.as_deref()),
            MainSetting::RecordingStop,
        ),
    ] {
        let state = configured.map_or((CandidateState::Disabled, None), |chord| {
            candidate_runtime_state(chord, runtime_generation, route_pending)
        });
        let chord = configured.map(|chord| chord.trim().to_owned());
        let route = if setting != MainSetting::Help && settings.radial.enabled && settings.radial.shared_tap_hold {
            RouteKind::SharedHook
        } else {
            RouteKind::LegacyPolling
        };
        let candidate = Candidate {
            id: EntryId::new(id),
            owner: Owner::Launcher,
            owner_label: "Launcher".into(),
            action_label: action.into(),
            chord: chord.clone(),
            route,
            scope: Scope::ProcessWide,
            source_revision: runtime_generation,
            expected_runtime_generation: configured.map(|_| runtime_generation),
            state: state.0.clone(),
            reason: state.1,
            edit: Some(EditDestination::MainSettings(setting)),
        };
        let related_action = match setting {
            MainSetting::Launcher => None,
            MainSetting::Quit => Some(RelatedAction::Quit),
            MainSetting::Help => Some(RelatedAction::Help),
            MainSetting::RecordingStop => Some(RelatedAction::RecordingStop),
        };
        let exact_shared = if setting == MainSetting::Launcher {
            shared_route_current
                && chord
                    .as_deref()
                    .and_then(parse_hotkey)
                    .is_some_and(|hotkey| applied_launcher_hotkey == Some(hotkey))
        } else {
            related_action.as_ref().is_some_and(|action| {
                shared_related_bindings.iter().any(|binding| {
                    Some(binding.hotkey) == chord.as_deref().and_then(parse_hotkey)
                        && &binding.action == action
                })
            })
        };
        let exact_legacy = if setting == MainSetting::RecordingStop {
            chord
                .as_deref()
                .and_then(parse_hotkey)
                .is_some_and(|hotkey| active_legacy_recording_stop == Some(hotkey))
        } else {
            chord
                .as_deref()
                .is_some_and(|chord| exact_legacy_trigger_active(active_legacy_triggers, chord))
        };
        if !route_pending
            && let Some(chord) = chord.as_deref()
            && (exact_shared
                || (setting == MainSetting::Help || !settings.radial.enabled || !settings.radial.shared_tap_hold) && exact_legacy)
        {
            main_receipts.push(receipt(id, chord, runtime_generation));
        }
        main_candidates.push(candidate);
    }
    let main_source = directory_source_snapshot(
        Source::MainSettings,
        source_publication_revision,
        main_candidates,
        main_receipts,
        route_pending.then_some(runtime_generation),
    );

    let mut screen_draw_candidates = Vec::new();
    let mut screen_draw_receipts = Vec::new();
    let screen_draw = match settings
        .plugin_settings
        .get("screen_draw")
        .cloned()
        .map(serde_json::from_value::<ScreenDrawSettings>)
        .transpose()
    {
        Ok(screen_draw) => Some(screen_draw.unwrap_or_default()),
        Err(_) => None,
    };
    let mut add_screen_route = |id: &str,
                                label: &str,
                                configured: Option<String>,
                                action: RelatedAction| {
        let parsed = configured.as_deref().and_then(parse_hotkey);
        let (state, reason) = match configured.as_deref() {
            None => (CandidateState::Disabled, None),
            Some(chord) => candidate_runtime_state(chord, runtime_generation, route_pending),
        };
        let route = if settings.radial.enabled && settings.radial.shared_tap_hold {
            RouteKind::SharedHook
        } else {
            RouteKind::LegacyPolling
        };
        let exact_shared = shared_related_bindings
            .iter()
            .any(|binding| binding.action == action && parsed == Some(binding.hotkey));
        let shared_mode = settings.radial.enabled && settings.radial.shared_tap_hold;
        let exact_legacy = !shared_mode
            && configured
                .as_deref()
                .is_some_and(|chord| exact_legacy_trigger_active(active_legacy_triggers, chord));
        let id_owned = id.to_owned();
        let chord_owned = configured.as_ref().map(|chord| chord.trim().to_owned());
        let expected_generation = configured.as_ref().map(|_| runtime_generation);
        // Screen Draw has no current settings editor. Keep these as truthful
        // inventory rows until a real editing owner exists.
        let edit = None;
        if !route_pending && chord_owned.is_some() && (exact_shared || exact_legacy) {
            screen_draw_receipts.push(receipt(
                &id_owned,
                chord_owned.as_deref().unwrap(),
                runtime_generation,
            ));
        }
        screen_draw_candidates.push(Candidate {
            id: EntryId::new(id_owned),
            owner: Owner::ScreenDraw,
            owner_label: "Screen Draw".into(),
            action_label: label.into(),
            chord: chord_owned,
            route,
            scope: Scope::ProcessWide,
            source_revision: runtime_generation,
            expected_runtime_generation: expected_generation,
            state,
            reason: reason.or_else(|| {
                (expected_generation.is_some() && !route_pending && !(exact_shared || exact_legacy))
                    .then_some(Reason::RouteNotAcknowledged)
            }),
            edit,
        });
    };
    match screen_draw.as_ref() {
        Some(screen_draw) => {
            add_screen_route(
                "screen_draw.launch",
                "Launch Screen Draw",
                screen_draw
                    .launch_hotkey
                    .as_ref()
                    .map(|chord| chord.as_str().to_owned()),
                RelatedAction::ScreenDrawLaunch,
            );
            add_screen_route(
                "screen_draw.emergency",
                "Emergency Screen Draw control",
                Some(screen_draw.emergency_hotkey.as_str().to_owned()),
                RelatedAction::ScreenDrawEmergency,
            );
            for (tool, chord) in &screen_draw.tool_hotkeys {
                let raw = chord.as_str().to_owned();
                let (state, reason) = if !chord.is_valid() {
                    (CandidateState::Invalid, Some(Reason::InvalidChord))
                } else if parse_hotkey(&raw).is_none() {
                    (
                        CandidateState::Unsupported,
                        Some(Reason::UnsupportedByRoute),
                    )
                } else {
                    (
                        CandidateState::Unknown,
                        Some(Reason::LocalRouteHasNoGlobalReceipt),
                    )
                };
                screen_draw_candidates.push(Candidate {
                    id: EntryId::new(format!("screen_draw.tool.{tool:?}")),
                    owner: Owner::ScreenDraw,
                    owner_label: "Screen Draw".into(),
                    action_label: format!("{tool:?} tool"),
                    chord: Some(raw),
                    route: RouteKind::Local,
                    scope: Scope::LocalSession,
                    source_revision: runtime_generation,
                    expected_runtime_generation: None,
                    state,
                    reason,
                    edit: None,
                });
            }
            for (id, label, chord) in [
                (
                    "screen_draw.thickness.increase",
                    "Increase thickness",
                    screen_draw.increase_thickness_hotkey.as_ref(),
                ),
                (
                    "screen_draw.thickness.decrease",
                    "Decrease thickness",
                    screen_draw.decrease_thickness_hotkey.as_ref(),
                ),
            ] {
                let raw = chord.map(|chord| chord.as_str().to_owned());
                let (state, reason) =
                    raw.as_deref()
                        .map_or((CandidateState::Disabled, None), |raw| {
                            if !chord.is_some_and(|chord| chord.is_valid()) {
                                (CandidateState::Invalid, Some(Reason::InvalidChord))
                            } else if parse_hotkey(raw).is_none() {
                                (
                                    CandidateState::Unsupported,
                                    Some(Reason::UnsupportedByRoute),
                                )
                            } else {
                                (
                                    CandidateState::Unknown,
                                    Some(Reason::LocalRouteHasNoGlobalReceipt),
                                )
                            }
                        });
                screen_draw_candidates.push(Candidate {
                    id: EntryId::new(id),
                    owner: Owner::ScreenDraw,
                    owner_label: "Screen Draw".into(),
                    action_label: label.into(),
                    chord: raw,
                    route: RouteKind::Local,
                    scope: Scope::LocalSession,
                    source_revision: runtime_generation,
                    expected_runtime_generation: None,
                    state,
                    reason,
                    edit: None,
                });
            }
            for (index, chord) in screen_draw.quick_color_hotkeys.iter().enumerate() {
                let raw = chord.as_ref().map(|chord| chord.as_str().to_owned());
                let (state, reason) =
                    raw.as_deref()
                        .map_or((CandidateState::Disabled, None), |raw| {
                            if !chord.as_ref().is_some_and(|chord| chord.is_valid()) {
                                (CandidateState::Invalid, Some(Reason::InvalidChord))
                            } else if parse_hotkey(raw).is_none() {
                                (
                                    CandidateState::Unsupported,
                                    Some(Reason::UnsupportedByRoute),
                                )
                            } else {
                                (
                                    CandidateState::Unknown,
                                    Some(Reason::LocalRouteHasNoGlobalReceipt),
                                )
                            }
                        });
                screen_draw_candidates.push(Candidate {
                    id: EntryId::new(format!("screen_draw.quick_color.{index}")),
                    owner: Owner::ScreenDraw,
                    owner_label: "Screen Draw".into(),
                    action_label: format!("Select quick color {}", index + 1),
                    chord: raw,
                    route: RouteKind::Local,
                    scope: Scope::LocalSession,
                    source_revision: runtime_generation,
                    expected_runtime_generation: None,
                    state,
                    reason,
                    edit: None,
                });
            }
        }
        None => {
            for (id, label) in [
                ("screen_draw.launch", "Launch Screen Draw"),
                ("screen_draw.emergency", "Emergency Screen Draw control"),
            ] {
                screen_draw_candidates.push(Candidate {
                    id: EntryId::new(id),
                    owner: Owner::ScreenDraw,
                    owner_label: "Screen Draw".into(),
                    action_label: label.into(),
                    chord: None,
                    route: RouteKind::SharedHook,
                    scope: Scope::ProcessWide,
                    source_revision: runtime_generation,
                    expected_runtime_generation: Some(runtime_generation),
                    state: CandidateState::Unavailable,
                    reason: Some(Reason::OwnerUnavailable),
                    edit: None,
                });
            }
        }
    }
    if let Some(runtime) = runtime_receipts {
        use crate::screen_draw::{ScreenDrawGlobalRoutes, ScreenDrawGlobalRoute, ScreenDrawRouteState};
        let routes = ScreenDrawGlobalRoutes::from_settings(settings);
        screen_draw_receipts.clear();
        for candidate in &mut screen_draw_candidates {
            let Some(route) = ScreenDrawGlobalRoute::ALL.into_iter()
                .find(|route| route.id() == candidate.id.as_str()) else { continue; };
            match routes.state(route) {
                ScreenDrawRouteState::Configured(hotkey) => {
                    let matching = runtime.screen_draw.iter().filter(|receipt|
                        receipt.id == candidate.id && receipt.source_revision == candidate.source_revision
                        && parse_hotkey(&receipt.chord) == Some(hotkey)
                        && candidate.chord.as_deref().and_then(parse_hotkey) == Some(hotkey)
                    ).collect::<Vec<_>>();
                    if matching.len() == 1 {
                        candidate.state = CandidateState::Configured;
                        candidate.reason = None;
                        candidate.expected_runtime_generation = Some(matching[0].generation);
                        screen_draw_receipts.push(matching[0].clone());
                    } else {
                        candidate.reason = Some(Reason::RouteNotAcknowledged);
                    }
                }
                ScreenDrawRouteState::Conflict(_) => {
                    candidate.state = CandidateState::Conflict;
                    candidate.reason = Some(Reason::ConflictsWithConfiguredRoute);
                }
                ScreenDrawRouteState::Invalid => {
                    candidate.state = CandidateState::Invalid;
                    candidate.reason = Some(Reason::InvalidChord);
                }
                ScreenDrawRouteState::Disabled => {
                    candidate.state = CandidateState::Disabled;
                    candidate.reason = None;
                }
            }
        }
    }
    let screen_draw_source = directory_source_snapshot(
        Source::ScreenDraw,
        source_publication_revision,
        screen_draw_candidates,
        screen_draw_receipts,
        route_pending.then_some(runtime_generation),
    );

    let mut paste_candidates = Vec::new();
    let mut paste_receipts = Vec::new();
    let paste_enabled = settings
        .enabled_plugins
        .as_ref()
        .is_none_or(|plugins| plugins.contains("paste_sequence"));
    let paste_route_kind = if settings.radial.enabled && settings.radial.shared_tap_hold {
        RouteKind::SharedHook
    } else {
        RouteKind::LegacyPolling
    };
    for (setting, id, label, configured, presentation, action) in [
        (
            PasteSetting::Next,
            "paste.next",
            "Advance to the next Paste Sequence step",
            settings.paste_sequence.next_hotkey.as_deref(),
            sequence_presentation.map(|presentation| &presentation.next),
            PasteSequenceHotkeyAction::Next,
        ),
        (
            PasteSetting::Cancel,
            "paste.cancel",
            "Cancel Paste Sequence playback",
            settings.paste_sequence.cancel_hotkey.as_deref(),
            sequence_presentation.map(|presentation| &presentation.cancel),
            PasteSequenceHotkeyAction::Cancel,
        ),
    ] {
        let (mut state, mut reason) = match configured {
            None => (CandidateState::Disabled, None),
            Some(_) if !paste_enabled => (CandidateState::Unavailable, Some(Reason::OwnerDisabled)),
            Some(chord) => candidate_runtime_state(chord, runtime_generation, route_pending),
        };
        let mut acknowledged_chord = None;
        if configured.is_some() && paste_enabled && !route_pending {
            match presentation {
                Some(SequenceShortcutPresentation::Active(chord))
                    if configured.is_some_and(|configured| configured.trim() == chord.trim())
                        && sequence_presentation.is_some_and(|presentation| {
                            presentation.generation == runtime_generation
                        })
                        && sequence_runtime_acknowledged
                        && if shared_route_current {
                            runtime_related_bindings.iter().any(|binding| {
                                binding.action == RelatedAction::PasteSequence(action.clone())
                                    && parse_hotkey(chord) == Some(binding.hotkey)
                            })
                        } else {
                            exact_legacy_trigger_active(active_legacy_triggers, chord)
                                || playback_bindings.iter().any(|binding| {
                                    binding.action == RelatedAction::PasteSequence(action.clone())
                                        && parse_hotkey(chord) == Some(binding.hotkey)
                                })
                        } =>
                {
                    state = CandidateState::Configured;
                    reason = None;
                    acknowledged_chord = Some(chord.as_str());
                }
                Some(SequenceShortcutPresentation::Inactive { reason: detail, .. }) => {
                    if sequence_omissions
                        .iter()
                        .any(|omission| omission.action == action)
                    {
                        state = CandidateState::OmittedByPrecedence;
                        reason = Some(Reason::OmittedByPrecedence);
                    } else if detail.to_ascii_lowercase().contains("unsupported") {
                        state = CandidateState::Unsupported;
                        reason = Some(Reason::UnsupportedByRoute);
                    } else if detail.to_ascii_lowercase().contains("disabled") {
                        state = CandidateState::Unavailable;
                        reason = Some(Reason::OwnerDisabled);
                    }
                }
                _ => {}
            }
            if reason.is_none()
                && sequence_runtime_acknowledged
                && !route_pending
                && !sequence_routes.iter().any(|route| route.action == action)
            {
                state = CandidateState::OmittedByPrecedence;
                reason = Some(Reason::OmittedByPrecedence);
            }
        }
        let chord = configured.map(|chord| chord.trim().to_owned());
        let candidate = Candidate {
            id: EntryId::new(id),
            owner: Owner::PasteSequences,
            owner_label: "Paste Sequences".into(),
            action_label: label.into(),
            chord: chord.clone(),
            route: paste_route_kind,
            scope: Scope::ProcessWide,
            source_revision: runtime_generation,
            expected_runtime_generation: configured.map(|_| runtime_generation),
            state,
            reason: reason.or_else(|| {
                (configured.is_some()
                    && acknowledged_chord.is_none()
                    && paste_enabled
                    && !route_pending)
                    .then_some(Reason::RouteNotAcknowledged)
            }),
            edit: Some(EditDestination::PasteSequence {
                sequence_id: None,
                setting,
            }),
        };
        if let (Some(chord), Some(acknowledged_chord)) = (chord.as_deref(), acknowledged_chord)
            && chord == acknowledged_chord
        {
            paste_receipts.push(receipt(id, chord, runtime_generation));
        }
        paste_candidates.push(candidate);
    }
    if let Some(snapshot) = sequence_snapshot {
        for sequence in snapshot.sequences() {
            let id = format!("paste.sequence.{}.start", sequence.id.get());
            let Some(hotkey) = sequence.hotkey.as_ref() else {
                paste_candidates.push(Candidate {
                    id: EntryId::new(id),
                    owner: Owner::PasteSequences,
                    owner_label: "Paste Sequences".into(),
                    action_label: sequence.name.clone(),
                    chord: None,
                    route: paste_route_kind,
                    scope: Scope::ProcessWide,
                    source_revision: runtime_generation,
                    expected_runtime_generation: None,
                    state: CandidateState::Disabled,
                    reason: None,
                    edit: Some(EditDestination::PasteSequence {
                        sequence_id: Some(sequence.id.get()),
                        setting: PasteSetting::Start,
                    }),
                });
                continue;
            };
            let chord = hotkey.as_str().trim().to_owned();
            let presentation_chord = sequence_presentation
                .filter(|presentation| presentation.generation == runtime_generation)
                .and_then(|presentation| {
                    presentation
                        .starts
                        .iter()
                        .find(|(active_id, active_chord)| {
                            *active_id == sequence.id && active_chord.trim() == chord
                        })
                        .map(|(_, chord)| chord.as_str())
                });
            let active_chord = presentation_chord.filter(|active_chord| {
                sequence_runtime_acknowledged
                    && if shared_route_current {
                        runtime_related_bindings.iter().any(|binding| {
                            binding.action
                                == RelatedAction::PasteSequence(PasteSequenceHotkeyAction::Start(
                                    sequence.id,
                                ))
                                && parse_hotkey(active_chord) == Some(binding.hotkey)
                        })
                    } else {
                        exact_legacy_trigger_active(active_legacy_triggers, active_chord)
                            || playback_bindings.iter().any(|binding| {
                                binding.action == RelatedAction::PasteSequence(
                                    PasteSequenceHotkeyAction::Start(sequence.id)
                                ) && parse_hotkey(active_chord) == Some(binding.hotkey)
                            })
                    }
            });
            let (state, reason) = if !paste_enabled {
                (CandidateState::Unavailable, Some(Reason::OwnerDisabled))
            } else if route_pending {
                (
                    CandidateState::Pending {
                        generation: runtime_generation,
                    },
                    None,
                )
            } else if parse_hotkey(&chord).is_none() {
                (CandidateState::Invalid, Some(Reason::InvalidChord))
            } else {
                (
                    CandidateState::Configured,
                    active_chord
                        .is_none()
                        .then_some(Reason::RouteNotAcknowledged),
                )
            };
            if !route_pending && let Some(active_chord) = active_chord {
                paste_receipts.push(receipt(&id, active_chord, runtime_generation));
            }
            paste_candidates.push(Candidate {
                id: EntryId::new(id),
                owner: Owner::PasteSequences,
                owner_label: "Paste Sequences".into(),
                action_label: sequence.name.clone(),
                chord: Some(chord),
                route: paste_route_kind,
                scope: Scope::ProcessWide,
                source_revision: runtime_generation,
                expected_runtime_generation: Some(runtime_generation),
                state,
                reason,
                edit: Some(EditDestination::PasteSequence {
                    sequence_id: Some(sequence.id.get()),
                    setting: PasteSetting::Start,
                }),
            });
        }
    } else {
        paste_candidates.push(Candidate {
            id: EntryId::new("paste.sequence.document"),
            owner: Owner::PasteSequences,
            owner_label: "Paste Sequences".into(),
            action_label: "Saved sequence start shortcuts unavailable".into(),
            chord: None,
            route: paste_route_kind,
            scope: Scope::ProcessWide,
            source_revision: runtime_generation,
            expected_runtime_generation: None,
            state: CandidateState::Unavailable,
            reason: Some(Reason::OwnerUnavailable),
            edit: None,
        });
    }
    if let Some(generation) = playback_generation {
        for candidate in &mut paste_candidates {
            candidate.expected_runtime_generation = candidate.expected_runtime_generation.map(|_| generation);
            if candidate.id.as_str().starts_with("paste.sequence.") {
                candidate.source_revision = sequence_snapshot.map_or(0, SequenceSnapshot::revision);
            }
        }
        for receipt in &mut paste_receipts {
            receipt.generation = generation;
            if receipt.id.as_str().starts_with("paste.sequence.") {
                receipt.source_revision = sequence_snapshot.map_or(0, SequenceSnapshot::revision);
            }
        }
    }
    let paste_source = directory_source_snapshot(
        Source::PasteSequences,
        source_publication_revision,
        paste_candidates,
        paste_receipts,
        route_pending.then_some(runtime_generation),
    );

    let related_acknowledged = runtime_related_bindings;
    let mut radial_candidates = Vec::new();
    let mut radial_receipts = Vec::new();
    for trigger in &radial_document.custom_triggers {
        let id = format!("radial.trigger.{}", trigger.id.as_str());
        let chord = trigger.chord.trim().to_owned();
        let local_scope = trigger.scope == crate::radial::model::TriggerScope::MenuLocal;
        let (mut state, mut reason) = if !settings.radial.enabled {
            (CandidateState::Disabled, Some(Reason::OwnerDisabled))
        } else if parse_hotkey(&chord).is_none() {
            (CandidateState::Invalid, Some(Reason::InvalidChord))
        } else if route_pending {
            (
                CandidateState::Pending {
                    generation: runtime_generation,
                },
                None,
            )
        } else {
            (
                CandidateState::Configured,
                Some(if local_scope {
                    Reason::LocalRouteHasNoGlobalReceipt
                } else {
                    Reason::RouteNotAcknowledged
                }),
            )
        };
        let direct = runtime_receipts.map_or(related_acknowledged, |runtime| runtime.radial_direct);
        let exact_related = !local_scope && settings.radial.enabled
            && direct.iter().filter(|binding| {
                binding.action
                    == RelatedAction::DirectMenu {
                        trigger_id: trigger.id.as_str().to_owned(),
                        menu_id: trigger.menu_id.clone(),
                    }
                    && parse_hotkey(&chord) == Some(binding.hotkey)
            }).count() == 1;
        if exact_related && !route_pending {
            state = CandidateState::Configured;
            reason = None;
            let mut applied = receipt(&id, &chord, radial_document.revision.0);
            if let Some(generation) = runtime_receipts.and_then(|runtime| runtime.radial_generation) {
                applied.generation = generation;
            }
            radial_receipts.push(applied);
        }
        let scope = if local_scope {
            Scope::MenuLocal(trigger.menu_id.as_str().to_owned())
        } else {
            Scope::Global
        };
        radial_candidates.push(Candidate {
            id: EntryId::new(id),
            owner: Owner::Radial,
            owner_label: "Radial".into(),
            action_label: "Open radial menu".into(),
            chord: Some(chord),
            route: RouteKind::Radial,
            scope,
            source_revision: radial_document.revision.0,
            expected_runtime_generation: runtime_receipts.and_then(|runtime| runtime.radial_generation)
                .or(Some(runtime_generation)),
            state,
            reason,
            edit: Some(EditDestination::RadialTrigger {
                trigger_id: trigger.id.as_str().to_owned(),
                menu_id: trigger.menu_id.as_str().to_owned(),
            }),
        });
    }
    for menu in &radial_document.menus {
        for cell in menu.rings.iter().flat_map(|ring| &ring.cells) {
            for shortcut in &cell.shortcuts {
                let chord = shortcut.chord.trim().to_owned();
                let local_scope = shortcut.scope == crate::radial::model::TriggerScope::MenuLocal;
                let (mut state, mut reason) = if !settings.radial.enabled
                    || (shortcut.scope == crate::radial::model::TriggerScope::Global
                        && !settings.radial.global_item_inputs)
                {
                    (CandidateState::Disabled, Some(Reason::OwnerDisabled))
                } else if parse_hotkey(&chord).is_none() {
                    (CandidateState::Invalid, Some(Reason::InvalidChord))
                } else if route_pending {
                    (
                        CandidateState::Pending {
                            generation: runtime_generation,
                        },
                        None,
                    )
                } else {
                    (CandidateState::Unknown, Some(Reason::RouteNotAcknowledged))
                };
                let installed = runtime_receipts.is_some_and(|runtime| {
                    let matches = |binding: &&crate::radial::item_input::ItemInputBinding| {
                        binding.menu_id == menu.id && binding.cell_id == cell.id
                            && binding.gesture == shortcut.gesture && binding.scope == shortcut.scope
                            && matches!(binding.trigger, crate::radial::item_input::ItemInputTrigger::Shortcut(key)
                                if Some(key) == parse_hotkey(&chord))
                    };
                    let same = cell.shortcuts.iter().filter(|other| other.gesture == shortcut.gesture
                        && other.scope == shortcut.scope && parse_hotkey(&other.chord) == parse_hotkey(&chord)).count();
                    same == 1 && runtime.radial_items.iter().filter(matches).count() == 1
                });
                let id = format!("radial.shortcut.{}", shortcut.id.as_str());
                let mut expected_generation = Some(runtime_generation);
                if installed && state == CandidateState::Unknown
                    && let Some(generation) = runtime_receipts.and_then(|runtime| runtime.radial_generation)
                {
                    state = CandidateState::Configured;
                    reason = None;
                    expected_generation = Some(generation);
                    radial_receipts.push(AppliedRouteReceipt {
                        id: EntryId::new(&id), chord: chord.clone(),
                        source_revision: radial_document.revision.0, generation,
                    });
                }
                radial_candidates.push(Candidate {
                    id: EntryId::new(id),
                    owner: Owner::Radial,
                    owner_label: "Radial".into(),
                    action_label: format!("Shortcut for {}", cell.label),
                    chord: Some(chord),
                    route: RouteKind::Radial,
                    scope: if local_scope {
                        Scope::MenuLocal(menu.id.as_str().to_owned())
                    } else {
                        Scope::Global
                    },
                    source_revision: radial_document.revision.0,
                    expected_runtime_generation: expected_generation,
                    state,
                    reason,
                    edit: Some(EditDestination::RadialShortcut {
                        menu_id: menu.id.as_str().to_owned(),
                        cell_id: cell.id.as_str().to_owned(),
                        shortcut_id: shortcut.id.as_str().to_owned(),
                    }),
                });
            }
        }
    }
    let radial_source = directory_source_snapshot(
        Source::Radial,
        source_publication_revision,
        radial_candidates,
        radial_receipts,
        route_pending.then_some(runtime_generation),
    );

    let mut macro_candidates = Vec::new();
    let mut macro_receipts = Vec::new();
    let mkmacro_enabled = settings
        .enabled_plugins
        .as_ref()
        .is_none_or(|plugins| plugins.contains("mkmacro"));
    if let Some(document) = macro_document {
        let reserved_refs = macro_reservations
            .iter()
            .map(|(name, chord)| (name.as_str(), chord.as_str()))
            .collect::<Vec<_>>();
        let macro_diagnostics = crate::mkmacro::hotkeys::validate_hotkeys(document, &reserved_refs);
        for entry in &document.macros {
            let id = format!("macro.playback.{}", entry.id);
            let chord = entry
                .hotkey
                .as_ref()
                .map(crate::mkmacro::hotkeys::canonical_hotkey);
            let diagnostics = macro_diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.macro_id == entry.id)
                .collect::<Vec<_>>();
            let invalid_scope = diagnostics.iter().any(|diagnostic| {
                diagnostic
                    .message
                    .starts_with("Invalid active-window hotkey matcher:")
            });
            let has_conflict = !diagnostics.is_empty();
            let (state, reason) = match chord.as_deref() {
                None => (CandidateState::Disabled, None),
                Some(_) if !mkmacro_enabled => {
                    (CandidateState::Unavailable, Some(Reason::OwnerDisabled))
                }
                Some(_) if !entry.enabled => {
                    (CandidateState::Disabled, Some(Reason::OwnerDisabled))
                }
                Some(chord) if parse_hotkey(chord).is_none() => {
                    (CandidateState::Invalid, Some(Reason::InvalidChord))
                }
                Some(_) if invalid_scope => (CandidateState::Invalid, Some(Reason::InvalidScope)),
                Some(_) if has_conflict => (
                    CandidateState::Conflict,
                    Some(Reason::ConflictsWithConfiguredRoute),
                ),
                Some(_) => (CandidateState::Unknown, Some(Reason::RouteNotAcknowledged)),
            };
            let scope = match &entry.hotkey_scope {
                crate::mkmacro::MkHotkeyScope::AnyWindow => Scope::Global,
                crate::mkmacro::MkHotkeyScope::ActiveWindow(_) => Scope::ActiveWindow,
            };
            macro_candidates.push(Candidate {
                id: EntryId::new(id),
                owner: Owner::MkMacro,
                owner_label: "MkMacro".into(),
                action_label: entry.name.clone(),
                chord,
                route: RouteKind::MacroPolling,
                scope,
                source_revision: macro_revision,
                expected_runtime_generation: None,
                state,
                reason,
                edit: Some(EditDestination::MacroPlayback { macro_id: entry.id }),
            });
        }
        for (id, label, hotkey, setting) in [
            (
                "macro.recorder.toggle",
                "Toggle macro recording",
                Some(&document.settings.record_toggle_hotkey),
                MacroRecorderSetting::RecordToggle,
            ),
            (
                "macro.recorder.pause_resume",
                "Pause or resume recording",
                document.settings.recorder.pause_resume_hotkey.as_ref(),
                MacroRecorderSetting::PauseResume,
            ),
            (
                "macro.recorder.marker",
                "Insert recording marker",
                document.settings.recorder.marker_hotkey.as_ref(),
                MacroRecorderSetting::Marker,
            ),
        ] {
            let chord = hotkey.map(crate::mkmacro::hotkeys::canonical_hotkey);
            let (state, reason) =
                chord
                    .as_deref()
                    .map_or((CandidateState::Disabled, None), |chord| {
                        if !mkmacro_enabled {
                            (CandidateState::Unavailable, Some(Reason::OwnerDisabled))
                        } else if parse_hotkey(chord).is_some() {
                            (CandidateState::Unknown, Some(Reason::RouteNotAcknowledged))
                        } else {
                            (CandidateState::Invalid, Some(Reason::InvalidChord))
                        }
                    });
            macro_candidates.push(Candidate {
                id: EntryId::new(id),
                owner: Owner::MkMacro,
                owner_label: "MkMacro recorder".into(),
                action_label: label.into(),
                chord,
                route: RouteKind::MacroPolling,
                scope: Scope::Global,
                source_revision: macro_revision,
                expected_runtime_generation: None,
                state,
                reason,
                edit: Some(EditDestination::MacroRecorder(setting)),
            });
        }
    } else {
        macro_candidates.push(Candidate {
            id: EntryId::new("macro.document"),
            owner: Owner::MkMacro,
            owner_label: "MkMacro".into(),
            action_label: "Macro shortcuts unavailable".into(),
            chord: None,
            route: RouteKind::MacroPolling,
            scope: Scope::Global,
            source_revision: macro_revision,
            expected_runtime_generation: None,
            state: CandidateState::Unavailable,
            reason: Some(Reason::OwnerUnavailable),
            edit: None,
        });
    }
    let mut macro_pending = None;
    if let (Some(document), Some(runtime)) = (macro_document, runtime_receipts) {
        use crate::mkmacro::hotkeys::{MacroHotkeyAction, MacroRouteState};
        use crate::mkmacro::recorder_hotkeys::RecorderControlAction;
        for candidate in &mut macro_candidates {
            let action = match &candidate.edit {
                Some(EditDestination::MacroPlayback { macro_id }) => MacroHotkeyAction::Playback(*macro_id),
                Some(EditDestination::MacroRecorder(setting)) => MacroHotkeyAction::Recorder(match setting {
                    MacroRecorderSetting::RecordToggle => RecorderControlAction::Toggle,
                    MacroRecorderSetting::PauseResume => RecorderControlAction::PauseResume,
                    MacroRecorderSetting::Marker => RecorderControlAction::Marker,
                }),
                _ => continue,
            };
            if !mkmacro_enabled || candidate.chord.is_none()
                || matches!(candidate.state, CandidateState::Disabled | CandidateState::Invalid | CandidateState::Conflict)
            { continue; }
            let matching = runtime.macros.iter()
                .filter(|receipt| std::ptr::eq(receipt.document.as_ref(), document))
                .flat_map(|receipt| receipt.routes.iter().map(move |route| (receipt.generation, route)))
                .filter(|(_, route)| route.action == action
                    && route.chord.as_deref().and_then(parse_hotkey).is_some()
                    && route.chord.as_deref().and_then(parse_hotkey)
                        == candidate.chord.as_deref().and_then(parse_hotkey))
                .collect::<Vec<_>>();
            if matching.len() != 1 { continue; }
            let (generation, route) = matching[0];
            candidate.expected_runtime_generation = Some(generation);
            match route.state {
                MacroRouteState::Active => {
                    candidate.state = CandidateState::Configured;
                    candidate.reason = None;
                    macro_receipts.push(AppliedRouteReceipt {
                        id: candidate.id.clone(), chord: candidate.chord.clone().unwrap_or_default(),
                        source_revision: candidate.source_revision, generation,
                    });
                }
                MacroRouteState::Pending => {
                    candidate.state = CandidateState::Pending { generation };
                    candidate.reason = None;
                    macro_pending = Some(generation);
                }
                MacroRouteState::Disabled => { candidate.state = CandidateState::Disabled; }
                MacroRouteState::InvalidChord | MacroRouteState::InvalidScope => {
                    candidate.state = CandidateState::Invalid;
                    candidate.reason = Some(if route.state == MacroRouteState::InvalidScope { Reason::InvalidScope } else { Reason::InvalidChord });
                }
                MacroRouteState::OmittedByReservation | MacroRouteState::OmittedByAmbiguity => {
                    candidate.state = CandidateState::Conflict;
                    candidate.reason = Some(Reason::ConflictsWithConfiguredRoute);
                }
                MacroRouteState::Unavailable => { candidate.state = CandidateState::Unavailable; }
            }
        }
    }
    let mut macro_source = SourceSnapshot::new(
        Source::Macros,
        source_publication_revision,
        macro_candidates,
        macro_receipts,
    );
    if let Some(generation) = macro_pending {
        macro_source = macro_source.with_pending_generation(generation);
    }

    vec![
        main_source,
        screen_draw_source,
        paste_source,
        radial_source,
        macro_source,
    ]
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HotkeyDirectoryPublicationKey {
    pub settings_generation: u64,
    pub configured_recording_stop_hotkey: Option<String>,
    pub radial_revision: u64,
    pub paste_document_revision: u64,
    pub macro_revision: u64,
    pub pending_route_generation: Option<u64>,
    pub listener_active: bool,
    pub shared_service_active: bool,
    pub shared_route_acknowledged: bool,
}
