//! Retained, read-only directory. Navigation never executes a shortcut.
use super::*;
use gpui_kit::base::Selectable;
use multi_launcher::hotkey::directory::{
    CandidateState, EditDestination, EntryId, MainSetting, RouteKind, Snapshot, Source, SourceSnapshot,
};
use multi_launcher::hotkey::directory::PasteSetting;
use multi_launcher::hotkey::directory_view::{
    compare_entries, conflict_text, entry_is_editable, matches_filter, reason_text, status_label,
    validate_edit_request, DirectorySort, HotkeyDirectoryEditRequest,
};
use multi_launcher::settings::Settings;

mod floating;
mod jump;
pub(super) use floating::{KEY as FLOATING_KEY, DEFAULT_SIZE, MIN_SIZE, MAX_SIZE, render_current_frame};

#[derive(Clone, Copy)]
struct NavigationOrigin {
    view: EntityId,
    window: WindowId,
    native: NativeWindow,
    visibility: u64,
    serial: u64,
    mount_owner: u64,
    mount_generation: u64,
}

#[derive(Clone)]
struct DirectoryDelivery {
    root: WeakEntity<RootWindow>,
    target: DirectoryTarget,
    request: HotkeyDirectoryEditRequest,
    origin: NavigationOrigin,
    mount: Option<utility_mount::MountReceipt>,
    host: AnyWindowHandle,
    native: NativeWindow,
    source: DirectorySourceCheck,
    sequence_receipt: Option<multi_launcher::paste_sequence::SequenceReadReceipt>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(usize)]
enum ToolbarControl {
    Presentation,
    Owner,
    Status,
    Conflicts,
    Refresh,
}

impl ToolbarControl {
    const ALL: [Self; 5] = [Self::Presentation, Self::Owner, Self::Status, Self::Conflicts, Self::Refresh];

    fn sort(self) -> Option<DirectorySort> {
        match self {
            Self::Owner => Some(DirectorySort::Owner),
            Self::Status => Some(DirectorySort::Status),
            Self::Conflicts => Some(DirectorySort::Conflicts),
            Self::Presentation | Self::Refresh => None,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Presentation => "presentation",
            Self::Owner => "sort-owner",
            Self::Status => "sort-status",
            Self::Conflicts => "sort-conflicts",
            Self::Refresh => "refresh",
        }
    }

    fn element_id(self) -> &'static str {
        match self {
            Self::Presentation => "directory-presentation",
            Self::Owner => "directory-owner",
            Self::Status => "directory-status",
            Self::Conflicts => "directory-conflicts",
            Self::Refresh => "directory-refresh",
        }
    }

    fn label(self, popout: bool) -> &'static str {
        match self {
            Self::Presentation if popout => "Dock",
            Self::Presentation => "Pop Out",
            Self::Owner => "Owner",
            Self::Status => "Status",
            Self::Conflicts => "Conflicts first",
            Self::Refresh => "Refresh",
        }
    }

    fn selected(self, sort: DirectorySort) -> Option<bool> {
        self.sort().map(|candidate| candidate == sort)
    }

    fn available(self, refreshing: bool, navigation_waiting: bool) -> bool {
        self != Self::Refresh || (!refreshing && !navigation_waiting)
    }

    fn order(self) -> u64 {
        // The filter is between the presentation button and the sort controls.
        self as u64 + u64::from(self != Self::Presentation)
    }
}

#[derive(Clone)]
enum DirectorySourceCheck {
    Runtime,
    Macro(Arc<multi_launcher::mkmacro::MkMacroDocument>),
    Sequence(std::path::PathBuf, multi_launcher::paste_sequence::SequenceSnapshot),
    Playback(std::path::PathBuf, multi_launcher::settings::PlaybackChordSnapshot),
}

impl DirectorySourceCheck {
    fn verify_disk(&self) -> Result<Option<multi_launcher::paste_sequence::SequenceReadReceipt>, &'static str> {
        match self {
            Self::Sequence(path, expected) => {
                let (actual, receipt) = multi_launcher::paste_sequence::SequenceStore::new(path.clone())
                    .load_with_receipt().map_err(|_| "The saved sequence could not be checked.")?;
                if actual != *expected { return Err("The saved sequence changed after publication."); }
                return Ok(Some(receipt));
            }
            Self::Playback(path, expected) => {
                let actual = Settings::playback_chord_snapshot(path)
                    .map_err(|_| "The playback shortcuts could not be checked.")?;
                if actual != *expected { return Err("The playback shortcuts changed after publication."); }
            }
            Self::Runtime | Self::Macro(_) => {}
        }
        Ok(None)
    }

    fn current(&self, root: &RootWindow) -> bool {
        match self {
            Self::Sequence(path, _) => *path == root.app_data_root.path().join(multi_launcher::paste_sequence::PASTE_SEQUENCES_FILE),
            Self::Playback(path, _) => path.as_path() == std::path::Path::new(&root.settings_path),
            Self::Macro(expected) => root.mkmacro_playback.lifetime.source.snapshot()
                .is_some_and(|current| Arc::ptr_eq(&current, expected)),
            Self::Runtime => true,
        }
    }
}

#[derive(Clone)]
enum DirectoryTarget {
    Settings(PasteSetting),
    Paste(Entity<paste_sequences::PasteSequencesView>, multi_launcher::paste_sequence::SequenceId, u64),
    Macro(Entity<mkmacro::Manager>, u64, Arc<multi_launcher::mkmacro::MkMacroDocument>),
    Recorder(Entity<mkmacro::Manager>, multi_launcher::hotkey::directory::MacroRecorderSetting, Arc<multi_launcher::mkmacro::MkMacroDocument>),
    Shortcut(Entity<radial_designer::Designer>, u64, String, String, String),
    Trigger(Entity<radial_designer::Designer>, u64, String, String),
    Gesture(Entity<gesture_editor::GestureEditor>, u64, EntryId, usize, usize),
}

impl DirectoryTarget {
    fn loaded(&self, cx: &App) -> Result<bool, &'static str> {
        match self {
            Self::Macro(view, ..) | Self::Recorder(view, ..) => view.read(cx).directory_loaded(),
            Self::Shortcut(view, ..) | Self::Trigger(view, ..) => view.read(cx).directory_loaded(),
            Self::Gesture(view, ..) => view.read(cx).directory_loaded(),
            Self::Settings(_) | Self::Paste(..) => Ok(true),
        }
    }

    fn mount(&self, cx: &App) -> Option<utility_mount::MountReceipt> {
        match self {
            Self::Paste(view, ..) => Some(view.read(cx).receipt()),
            Self::Macro(view, ..) | Self::Recorder(view, ..) => Some(view.read(cx).mount.clone()),
            Self::Gesture(view, ..) => Some(view.read(cx).mount_receipt()),
            Self::Settings(_) | Self::Shortcut(..) | Self::Trigger(..) => None,
        }
    }

    fn host(&self, root: &RootWindow, cx: &App) -> Option<AnyWindowHandle> {
        match self {
            Self::Settings(_) => root.root_window,
            Self::Paste(view, ..) => Some(view.read(cx).host),
            Self::Macro(view, ..) | Self::Recorder(view, ..) => Some(view.read(cx).host),
            Self::Shortcut(_, ..) | Self::Trigger(..) => root.radial_designer.as_ref().map(|(host, _)| *host),
            Self::Gesture(view, ..) => Some(view.read(cx).host),
        }
    }

    fn current(&self, root: &RootWindow) -> bool {
        match self {
            Self::Settings(_) => true,
            Self::Paste(view, ..) => root.paste_sequences.as_ref().is_some_and(|v| v.entity_id() == view.entity_id()),
            Self::Macro(view, ..) | Self::Recorder(view, ..) => root.mkmacro.as_ref().is_some_and(|v| v.entity_id() == view.entity_id()),
            Self::Shortcut(view, ..) | Self::Trigger(view, ..) => root.radial_designer.as_ref().is_some_and(|(_, v)| v.entity_id() == view.entity_id()),
            Self::Gesture(view, ..) => root.gesture_editor.as_ref().is_some_and(|v| v.entity_id() == view.entity_id()),
        }
    }

    fn deliver(self, window: &mut Window, cx: &mut App) -> Result<(), &'static str> {
        if !window.is_window_active() || checked_native_window(window).ok().flatten().is_none()
            || window.has_active_dialog(cx) || window.has_active_prompt()
        { return Err("The destination window is unavailable."); }
        match self {
            Self::Settings(_) => Err("Settings requires its owning host."),
            Self::Paste(view, id, revision) => view.update(cx, |view, cx| view.reveal_directory_sequence(id, revision, window, cx)),
            Self::Macro(view, id, document) => view.update(cx, |view, cx| view.reveal_directory_macro(id, &document, window, cx)),
            Self::Recorder(view, setting, document) => view.update(cx, |view, cx| view.reveal_directory_recorder(setting, &document, window, cx)),
            Self::Shortcut(view, revision, menu, cell, shortcut) => view.update(cx, |view, cx| {
                view.reveal_directory_shortcut(revision, &menu, &cell, &shortcut, window, cx)
            }),
            Self::Trigger(view, revision, menu, trigger) => view.update(cx, |view, cx| {
                view.reveal_directory_trigger(revision, &menu, &trigger, window, cx)
            }),
            Self::Gesture(view, publication, entry, gesture, binding) => view.update(cx, |view, cx| {
                view.reveal_directory_binding(publication, &entry, gesture, binding, window, cx)
            }),
        }
    }
}

impl DirectoryDelivery {
    fn current(&self, window: &Window, cx: &App) -> bool {
        let Some(root) = self.root.upgrade() else { return false; };
        let root = root.read(cx);
        root.directory_request_current(&self.request, self.origin, cx) && self.target.current(root)
            && self.source.current(root)
            && self.target.host(root, cx).is_some_and(|h| h.window_id() == self.host.window_id())
            && window.window_handle().window_id() == self.host.window_id()
            && checked_native_window(window).ok().flatten() == Some(self.native)
            && match (&self.mount, self.target.mount(cx)) {
                (Some(issued), Some(live)) => issued.is_current() && issued.matches(&live),
                (None, None) => true,
                _ => false,
            }
    }

    fn resume(mut self, cx: &mut App) {
        let Some(root) = self.root.upgrade() else { return; };
        root.update(cx, |_, cx| {
            cx.spawn(async move |root, cx| {
                let source = self.source.clone();
                let checked = cx.background_executor().spawn(async move { source.verify_disk() }).await;
                let Some(root) = root.upgrade() else { return; };
                let current = checked.is_ok() && root.update(cx, |root, _| self.source.current(root));
                if !current {
                    root.update(cx, |root, cx| {
                        root.restart_status = Some(checked.err().unwrap_or("The shortcut source changed.").into());
                        root.complete_directory_navigation(self.origin, cx);
                        cx.notify();
                    });
                    return;
                }
                self.sequence_receipt = checked.ok().flatten();
                let host = self.host;
                let fallback = root.clone();
                let origin = self.origin;
                let updated = host.update(cx, |_, window, _| {
                    window.on_next_frame(move |window, cx| self.finish(window, cx));
                });
                if updated.is_err() {
                    fallback.update(cx, |root, cx| root.complete_directory_navigation(origin, cx));
                }
            }).detach();
        });
    }

    fn finish(self, window: &mut Window, cx: &mut App) {
        let Some(root) = self.root.upgrade() else { return; };
        if !self.current(window, cx) || current_foreground_identity() != Some(self.native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
        {
            root.update(cx, |root, cx| root.complete_directory_navigation(self.origin, cx));
            return;
        }
        match self.target.loaded(cx) {
            Ok(false) => {
                let directory = root.read(cx).hotkey_directory.clone();
                if let Some(directory) = directory {
                    directory.update(cx, |view, cx| view.watch_destination(self, cx));
                }
                return;
            }
            Err(error) => {
                root.update(cx, |root, cx| {
                    root.restart_status = Some(error.into());
                    root.complete_directory_navigation(self.origin, cx);
                    cx.notify();
                });
                return;
            }
            Ok(true) => {}
        }
        let origin = self.origin;
        let settings = matches!(self.target, DirectoryTarget::Settings(_));
        let result = match self.target {
            DirectoryTarget::Settings(setting) => root.update(cx, |root, cx| {
                if !root.open_settings_editor(window, cx, SettingsOpenOrigin::Menu, None) {
                    return Err("Settings is open in another window.");
                }
                root.open_settings_playback_section(window, cx);
                let view = root.settings_actions.clone().ok_or("Paste settings are unavailable.")?;
                let shell = root.settings_editor.shell_receipt().ok_or("Settings is unavailable.")?;
                let root = cx.weak_entity();
                let request = self.request.clone();
                let origin = self.origin;
                let source = self.source.clone();
                let host = self.host;
                cx.spawn(async move |_, cx| {
                    let check = source.clone();
                    let checked = cx.background_executor().spawn(async move { check.verify_disk() }).await;
                    let Some(owner) = root.upgrade() else { return; };
                    let fallback = owner.clone();
                    let updated = host.update(cx, |_, window, _| {
                        window.on_next_frame(move |window, cx| {
                            let current = {
                                let root = owner.read(cx);
                                checked.is_ok() && source.current(root)
                                    && root.directory_request_current(&request, origin, cx)
                                    && root.settings_shell_host_current(&shell, window.window_handle().window_id(), cx)
                                    && root.settings_actions.as_ref().is_some_and(|v| v.entity_id() == view.entity_id())
                            };
                            if current && window.is_window_active()
                                && current_foreground_identity() == Some(shell.native().identity)
                                && !window.has_active_dialog(cx) && !window.has_active_prompt()
                            {
                                view.update(cx, |view, cx| view.focus_directory_playback(setting, window, cx));
                            }
                            owner.update(cx, |root, cx| root.complete_directory_navigation(origin, cx));
                        });
                    });
                    if updated.is_err() {
                        fallback.update(cx, |root, cx| root.complete_directory_navigation(origin, cx));
                    }
                }).detach();
                Ok(())
            }),
            target @ DirectoryTarget::Paste(..) => self.sequence_receipt.as_ref()
                .and_then(|receipt| receipt.try_claim(|| target.deliver(window, cx)))
                .unwrap_or(Err("The saved sequence changed or is being written.")),
            target => target.deliver(window, cx),
        };
        if let Err(error) = result {
            root.update(cx, |root, cx| { root.restart_status = Some(error.into()); cx.notify(); });
        }
        if !settings || result.is_err() {
            root.update(cx, |root, cx| root.complete_directory_navigation(origin, cx));
        }
    }
}

fn directory_activation_allowed(
    current: bool, foreground: Option<ForegroundIdentity>, origin: ForegroundIdentity, destination: ForegroundIdentity,
) -> bool {
    current && foreground.is_some_and(|identity| identity == origin || identity == destination)
}

fn preserve_directory_navigation(waiting: bool, same_evidence: bool) -> bool {
    waiting && same_evidence
}

fn navigation_current(serial: u64, current: u64, same_view: bool, same_window: bool) -> bool {
    serial == current && same_view && same_window
}

fn navigation_mount_current(owner: u64, generation: u64, mount: &utility_mount::MountReceipt) -> bool {
    mount.is_current() && mount.owner_identity() == owner && mount.generation() == generation
}

#[derive(Clone)]
struct MacroReceipts(Vec<multi_launcher::mkmacro::hotkeys::MacroHotkeyReceipt>);

impl std::fmt::Debug for MacroReceipts {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_tuple("MacroReceipts").field(&self.0.len()).finish()
    }
}

impl PartialEq for MacroReceipts {
    fn eq(&self, other: &Self) -> bool {
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(left, right)|
            Arc::ptr_eq(&left.document, &right.document) && left.generation == right.generation
                && left.routes == right.routes)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Evidence {
    radial_revision: u64,
    routes: Option<(u64, Option<Hotkey>, Vec<Hotkey>)>,
    related: Vec<multi_launcher::hotkey::launcher_invocation::RelatedBinding>,
    recording_stop: Option<Hotkey>,
    playback: Option<(
        multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcutGeneration,
        Vec<multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcutRoute>,
    )>,
    gestures: SourceSnapshot,
    playback_pending: bool,
    launcher_pending: Option<u64>,
    radial: Option<(u64, Arc<crate::RadialDocument>, Vec<multi_launcher::radial::item_input::ItemInputBinding>,
        Vec<multi_launcher::hotkey::launcher_invocation::RelatedBinding>)>,
    macros: MacroReceipts,
}

#[derive(Default)]
pub(super) struct Publisher {
    revision: u64,
    evidence: Option<Evidence>,
    sources: Vec<SourceSnapshot>,
    snapshot: Option<Snapshot>,
    macro_document: Option<Arc<multi_launcher::mkmacro::MkMacroDocument>>,
}

impl Publisher {
    fn publish(&mut self, evidence: Evidence, sources: Vec<SourceSnapshot>,
        macros: Option<Arc<multi_launcher::mkmacro::MkMacroDocument>>) -> Option<Snapshot> {
        let same_macro = match (self.macro_document.as_ref(), macros.as_ref()) {
            (Some(previous), Some(current)) => Arc::ptr_eq(previous, current),
            (None, None) => true,
            _ => false,
        };
        if self.evidence.as_ref() != Some(&evidence) || self.sources != sources || !same_macro {
            self.revision = self.revision.checked_add(1)?;
            let mut stamped = sources.clone();
            for source in &mut stamped {
                if source.source != Source::MouseGestures {
                    source.revision = self.revision;
                }
                if source.source == Source::Macros {
                    for candidate in Arc::make_mut(&mut source.candidates) {
                        candidate.source_revision = self.revision;
                    }
                    for receipt in Arc::make_mut(&mut source.applied_routes) {
                        receipt.source_revision = self.revision;
                    }
                }
            }
            if let Some(previous) = &self.snapshot {
                for source in &mut stamped {
                    if source.pending_generation.is_some()
                        && let Some(merged) = previous.replacing_source(self.revision, source.clone())
                        && let Some(merged_source) = merged.source_snapshot(source.source)
                    {
                        *source = merged_source.clone();
                    }
                }
            }
            self.snapshot = Some(Snapshot::from_sources(self.revision, stamped));
            self.evidence = Some(evidence);
            self.sources = sources;
            self.macro_document = macros;
        }
        self.snapshot.clone()
    }
}

fn evidence(root: &RootWindow) -> Evidence {
    #[cfg(windows)]
    let routes = root.invocation.directory_routes();
    #[cfg(not(windows))]
    let routes = None;
    #[cfg(windows)]
    let (related, recording_stop) = (root.invocation.directory_related(), root.invocation.directory_recording_stop());
    #[cfg(not(windows))]
    let (related, recording_stop) = (Vec::new(), None);
    let playback = root.invocation.playback_installation().filter(|_| !root.invocation.playback_edit_blocked())
        .map(|(_, installed)| (installed.generation, installed.routes));
    #[cfg(windows)]
    let radial = root.invocation.accepted_radial_receipt();
    #[cfg(not(windows))]
    let radial = None;
    let macros = MacroReceipts(root.mkmacro_playback.lifetime.hotkey_receipts().unwrap_or_default());
    Evidence {
        radial_revision: root.radial_runtime.directory_document().revision.0,
        routes, playback,
        related, recording_stop,
        gestures: multi_launcher::plugins::mouse_gestures::hotkey_directory_source(),
        playback_pending: root.invocation.playback_edit_blocked(),
        launcher_pending: root.invocation.directory_pending(),
        radial,
        macros,
    }
}

fn playback_bindings(evidence: &Evidence) -> Vec<multi_launcher::hotkey::launcher_invocation::RelatedBinding> {
    use multi_launcher::hotkey::launcher_invocation::{RelatedAction, RelatedBinding, PasteSequenceHotkeyAction};
    use multi_launcher::hotkey::launcher_invocation::playback_shortcuts::PlaybackShortcut;
    evidence.playback.iter().flat_map(|(_, routes)| routes).map(|route| RelatedBinding {
        hotkey: route.hotkey,
        action: RelatedAction::PasteSequence(match route.shortcut {
            PlaybackShortcut::Next => PasteSequenceHotkeyAction::Next,
            PlaybackShortcut::Cancel => PasteSequenceHotkeyAction::Cancel,
            PlaybackShortcut::Start(id) => PasteSequenceHotkeyAction::Start(id),
        }),
    }).collect()
}

struct Loaded {
    settings: Settings,
    sequences: Option<multi_launcher::paste_sequence::SequenceSnapshot>,
    routes: Vec<crate::PasteSequenceHotkeyRoute>,
    omissions: Vec<crate::PasteSequenceRouteOmission>,
    macros: Option<Arc<multi_launcher::mkmacro::MkMacroDocument>>,
    playback_chords: Option<multi_launcher::settings::PlaybackChordSnapshot>,
}

fn project(settings: &Settings, document: &multi_launcher::radial::model::RadialDocument,
    evidence: &Evidence, loaded: &Loaded,
    screen_draw: &[multi_launcher::hotkey::directory::AppliedRouteReceipt]) -> Vec<SourceSnapshot> {
    use multi_launcher::hotkey::directory_projection::{project_directory_sources, DirectoryProjectionInputs, DirectoryRuntimeReceipts};
    let generation = evidence.routes.as_ref().map_or(0, |(generation, _, _)| *generation);
    let shared = evidence.routes.as_ref().and_then(|(_, shared, _)| *shared)
        .filter(|hotkey| settings.radial.enabled && settings.radial.shared_tap_hold && *hotkey == settings.hotkey());
    let polling = evidence.routes.as_ref().map_or(&[][..], |(_, _, polling)| polling.as_slice());
    let playback = playback_bindings(evidence);
    let routes: Vec<_> = loaded.routes.iter().filter(|route| playback.iter().any(|binding|
        binding.hotkey == route.hotkey && binding.action ==
            multi_launcher::hotkey::launcher_invocation::RelatedAction::PasteSequence(route.action.clone())
    )).cloned().collect();
    let mut related = playback.clone();
    related.extend(evidence.related.iter().cloned());
    let mut presentation = crate::paste_sequence_route_presentation(settings, generation, &routes,
        &loaded.omissions, crate::active_physical_paste_policy(settings, document, &routes));
    for route in &routes {
        use multi_launcher::paste_sequence::SequenceShortcutPresentation::Active;
        match route.action {
            multi_launcher::hotkey::launcher_invocation::PasteSequenceHotkeyAction::Next =>
                presentation.next = Active(route.chord.clone()),
            multi_launcher::hotkey::launcher_invocation::PasteSequenceHotkeyAction::Cancel =>
                presentation.cancel = Active(route.chord.clone()),
            _ => {}
        }
    }
    let mut reserved = crate::reserved_launcher_hotkeys_with_sequences(settings, &loaded.routes);
    if settings.radial.enabled {
        reserved.extend(crate::radial_global_hotkey_reservations(settings, document));
    }
    let radial = evidence.radial.as_ref().filter(|(_, current, _, _)| std::ptr::eq(current.as_ref(), document));
    let runtime = DirectoryRuntimeReceipts {
        screen_draw,
        radial_generation: radial.map(|(generation, ..)| *generation),
        radial_items: radial.map_or(&[], |(_, _, items, _)| items.as_slice()),
        radial_direct: radial.map_or(&[], |(_, _, _, direct)| direct.as_slice()),
        macros: &evidence.macros.0,
    };
    let mut sources = project_directory_sources(DirectoryProjectionInputs {
        settings, configured_recording_stop_hotkey: None, radial_document: document,
        sequence_snapshot: loaded.sequences.as_ref(), sequence_routes: &routes,
        sequence_presentation: Some(&presentation), sequence_omissions: &loaded.omissions,
        macro_document: loaded.macros.as_deref(), macro_revision: 0,
        active_legacy_triggers: polling, active_legacy_recording_stop: evidence.recording_stop,
        runtime_route_current: shared.is_some(), applied_launcher_hotkey: shared,
        runtime_related_bindings: &related, playback_bindings: &playback,
        playback_generation: evidence.playback.as_ref().map(|(generation, _)| generation.routes),
        runtime_generation: generation, sequence_runtime_acknowledged: evidence.playback.is_some(),
        route_pending: evidence.launcher_pending.is_some(), source_publication_revision: 0, macro_reservations: &reserved,
        runtime_receipts: Some(&runtime),
    });
    for source in &mut sources {
        if source.source == Source::MainSettings {
            for candidate in Arc::make_mut(&mut source.candidates) {
                if candidate.id.as_str() == "main.help" {
                    candidate.route = RouteKind::LegacyPolling;
                }
                if let Some(generation) = evidence.launcher_pending
                    && matches!(candidate.id.as_str(), "main.launcher" | "main.help")
                    && candidate.state == CandidateState::Configured
                {
                    candidate.state = CandidateState::Pending { generation };
                    candidate.expected_runtime_generation = Some(generation);
                }
            }
            if let Some(generation) = evidence.launcher_pending {
                source.pending_generation = Some(generation);
                let mut receipts = source.applied_routes.to_vec();
                receipts.retain(|receipt| !matches!(receipt.id.as_str(), "main.launcher" | "main.help"));
                source.applied_routes = receipts.into();
            }
        }
    }
    if evidence.playback_pending {
        for source in &mut sources {
            if source.source == Source::PasteSequences {
                source.pending_generation = Some(generation);
                source.applied_routes = Arc::from([]);
                for candidate in Arc::make_mut(&mut source.candidates) {
                    if candidate.chord.is_some() && matches!(candidate.state,
                        CandidateState::Configured | CandidateState::OmittedByPrecedence | CandidateState::Unknown) {
                        candidate.state = CandidateState::Pending { generation };
                        candidate.expected_runtime_generation = Some(generation);
                    }
                }
            }
        }
    }
    sources.push(evidence.gestures.clone());
    sources
}

type RowKey = (Source, EntryId);

fn current_row(snapshot: &Snapshot, key: &RowKey, publication: u64) -> bool {
    snapshot.publication() == publication && snapshot.identity_count(key.0, &key.1) == 1
        && snapshot.entries().iter().any(|row| row.source == key.0 && row.id == key.1)
}

fn row_edit(snapshot: &Snapshot, entry: &multi_launcher::hotkey::directory::Entry, unique: bool) -> Option<HotkeyDirectoryEditRequest> {
    if !entry_is_editable(entry) || !unique { return None; }
    Some(HotkeyDirectoryEditRequest {
        publication: snapshot.publication(), source: entry.source, entry_id: entry.id.clone(),
        source_publication_revision: snapshot.source_revision(entry.source)?,
        source_revision: entry.source_revision, owner: entry.owner, destination: entry.edit.clone()?,
    })
}

pub(super) struct DirectoryView {
    selected: Option<RowKey>,
    unique_rows: std::collections::HashSet<RowKey>,
    row_focus: std::collections::HashMap<RowKey, [FocusHandle; 2]>,
    toolbar_focus: [FocusHandle; ToolbarControl::ALL.len()],
    rows_scroll: ScrollHandle,
    jump: Option<std::rc::Rc<std::cell::RefCell<jump::Panel>>>,
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) host: AnyWindowHandle,
    native: Option<NativeWindow>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    pub(super) open: bool,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    title_focus: FocusHandle,
    resize_focus: FocusHandle,
    pub(super) geometry_error: Option<String>,
    pub(super) presentation_error: Option<String>,
    input: Entity<InputState>,
    _subscription: Subscription,
    sort: DirectorySort,
    publication: Option<Evidence>,
    snapshot: Option<Snapshot>,
    request: u64,
    refreshing: bool,
    refresh_again: bool,
    pending_watch: Option<Subscription>,
    navigation_waiting: bool,
    status: Option<String>,
}

impl DirectoryView {
    pub(super) fn schedule_refresh(&mut self, cx: &mut Context<Self>) {
        let view = cx.entity().downgrade();
        cx.defer(move |cx| {
            if let Some(view) = view.upgrade() {
                view.update(cx, |view, cx| {
                    if view.open && !view.rehosting && view.mount.is_current() { view.refresh(None, cx); }
                });
            }
        });
    }

    pub(super) fn receipt(&self) -> utility_mount::MountReceipt { self.mount.clone() }

    pub(super) fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.popout == popout && self.host.window_id() == id && self.mount.is_current()
    }

    pub(super) fn replace(&mut self, host: AnyWindowHandle, native: Option<NativeWindow>, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.input.read(cx).value().to_string();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search shortcuts"));
        input.update(cx, |input, cx| input.set_value(query, window, cx));
        let subscription = cx.subscribe(&input, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        self.input = input;
        self.row_focus.clear();
        self.toolbar_focus = std::array::from_fn(|_| cx.focus_handle());
        self.jump = None;
        self.rows_scroll = ScrollHandle::new();
        self._subscription = subscription;
        self.mount = self.owner.attach();
        self.host = host;
        self.native = native;
        self.title_focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
        self.request = self.request.wrapping_add(1);
        self.pending_watch.take();
        self.navigation_waiting = false;
        self.refreshing = false;
        self.refresh_again = false;
        cx.notify();
    }

    pub(super) fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.owner.retire();
        self.request = self.request.wrapping_add(1);
        self.pending_watch.take();
        self.navigation_waiting = false;
        cx.notify();
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.input.focus_handle(cx).focus(window, cx);
    }

    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open && (self.input.focus_handle(cx).is_focused(window)
            || self.row_focus.values().flatten().any(|focus| focus.is_focused(window))
            || self.toolbar_focus.iter().any(|focus| focus.is_focused(window))
            || self.title_focus.is_focused(window) || self.resize_focus.is_focused(window))
    }

    fn toolbar_enabled(&self, control: ToolbarControl, cx: &Context<Self>) -> bool {
        self.open && !self.rehosting && self.mount.is_current()
            && control.available(self.refreshing, self.navigation_waiting)
            && self.root.upgrade().is_some_and(|root| {
                let root = root.read(cx);
                !root.restart_admission.is_fenced()
                    && root.hotkey_directory.as_ref().is_some_and(|view| view.entity_id() == cx.entity_id())
            })
    }

    fn activate_toolbar(
        &mut self, control: ToolbarControl, mount: &utility_mount::MountReceipt,
        window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.toolbar_enabled(control, cx) || !self.mount.matches(mount) || !mount.is_current()
            || !self.mounted(window.window_handle().window_id(), self.popout) || !window.is_window_active()
            || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.native.is_some_and(|native| checked_native_window(window).ok().flatten() != Some(native)
                || current_foreground_identity() != Some(native.identity))
        { return; }
        if let Some(sort) = control.sort() {
            self.sort = sort;
            cx.notify();
        } else {
            match control {
                ToolbarControl::Presentation => self.request_rehost(!self.popout, true, cx),
                ToolbarControl::Refresh => { self.refresh(None, cx); cx.notify(); }
                _ => {}
            }
        }
    }

    fn toolbar_button(&self, control: ToolbarControl, jump: &jump::Paint, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.toolbar_enabled(control, cx);
        let label = control.label(self.popout);
        let mount = self.mount.clone();
        let mut button = Button::new(control.element_id())
            .label(label)
            .on_click(cx.listener(move |view, _, window, cx| view.activate_toolbar(control, &mount, window, cx)));
        if let Some(selected) = control.selected(self.sort) {
            button = button.selected(selected).toggled(selected);
        }
        jump.button(button, control.name(), label, control.order(), &self.toolbar_focus[control as usize], enabled, cx)
    }

    pub(super) fn handle_escape(&mut self, window: &mut Window, cx: &mut Context<Self>, held: bool) -> bool {
        if self.rehosting || !self.mounted(window.window_handle().window_id(), self.popout)
            || !self.owns_focus(window, cx) || window.has_active_dialog(cx) { return false; }
        window.prevent_default();
        if !held {
            let view = cx.entity().downgrade();
            let mount = self.mount.clone();
            window.defer(cx, move |window, cx| {
                if let Some(view) = view.upgrade() {
                    view.update(cx, |view, cx| { if view.mount.matches(&mount) && mount.is_current() { view.close(window, cx); } });
                }
            });
        }
        true
    }

    pub(super) fn resize_focused(&self, window: &Window) -> bool { self.resize_focus.is_focused(window) }

    pub(super) fn request_rehost(&mut self, popout: bool, activate: bool, cx: &mut Context<Self>) {
        if self.rehosting || !self.open || self.popout == popout || !self.mount.is_current() { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let revision = root.read(cx).root_visibility.request_revision.load(Ordering::Acquire);
        let gesture = self.native.map(|source| hash_dock::Gesture {
            source, foreground_authorized: activate && native_window_is_valid(source)
                && current_foreground_identity() == Some(source.identity), visibility_revision: revision,
        });
        self.rehosting = true;
        self.pending_watch.take();
        self.navigation_waiting = false;
        self.request = self.request.wrapping_add(1);
        self.refreshing = false;
        self.refresh_again = false;
        let source = self.mount.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| root.start_hotkey_directory_rehost(popout, gesture, source, cx));
        }).detach();
        cx.notify();
    }

    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.rehosting || !self.mounted(window.window_handle().window_id(), self.popout) { return; }
        if self.popout {
            let _ = self.root.update(cx, |root, cx| root.drain_hotkey_directory_geometry(cx, true));
            self.shutdown(cx);
            window.remove_window();
        } else {
            self.shutdown(cx);
            let _ = self.root.update(cx, |root, cx| {
                root.floating_workspace.unmount(FLOATING_KEY);
                root.query.focus_handle(cx).focus(window, cx);
                cx.notify();
            });
        }
    }

    fn watch_destination(&mut self, delivery: DirectoryDelivery, cx: &mut Context<Self>) {
        self.navigation_waiting = true;
        macro_rules! watch {
            ($view:expr) => {{
                let delivery = delivery.clone();
                cx.observe(&$view, move |view, _, cx| {
                    if !matches!(delivery.target.loaded(cx), Ok(false)) {
                        view.pending_watch.take();
                        let delivery = delivery.clone();
                        cx.defer(move |cx| delivery.resume(cx));
                    }
                })
            }};
        }
        self.pending_watch = Some(match delivery.target.clone() {
            DirectoryTarget::Macro(view, ..) | DirectoryTarget::Recorder(view, ..) => watch!(view),
            DirectoryTarget::Shortcut(view, ..) | DirectoryTarget::Trigger(view, ..) => watch!(view),
            DirectoryTarget::Gesture(view, ..) => watch!(view),
            DirectoryTarget::Settings(_) | DirectoryTarget::Paste(..) => return,
        });
    }

    fn new(root: WeakEntity<RootWindow>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search shortcuts"));
        let subscription = cx.subscribe(&input, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        Self { root, host: window.window_handle(), native: checked_native_window(window).ok().flatten(),
            owner, mount, open: true, popout: false, rehosting: false,
            title_focus: cx.focus_handle(), resize_focus: cx.focus_handle(), geometry_error: None, presentation_error: None,
            input, _subscription: subscription, sort: DirectorySort::Owner,
            toolbar_focus: std::array::from_fn(|_| cx.focus_handle()),
            selected: None, unique_rows: Default::default(), row_focus: Default::default(), rows_scroll: ScrollHandle::new(), jump: None,
            publication: None, snapshot: None, request: 0, refreshing: false, refresh_again: false, pending_watch: None, navigation_waiting: false, status: None }
    }

    fn refresh(&mut self, edit: Option<(HotkeyDirectoryEditRequest, WindowId, NativeWindow)>, cx: &mut Context<Self>) {
        self.pending_watch.take();
        self.navigation_waiting = false;
        self.request = self.request.wrapping_add(1);
        self.refreshing = true;
        self.refresh_again = false;
        let request = self.request;
        let Some(root) = self.root.upgrade() else { return; };
        let path = root.read(cx).settings_path.clone();
        let settings_path = path.clone();
        let profile = root.read(cx).app_data_root.clone();
        let macro_source = root.read(cx).mkmacro_playback.lifetime.source.clone();
        let current_evidence = evidence(root.read(cx));
        let document = root.read(cx).radial_runtime.directory_document();
        let validation_document = document.clone();
        let check_navigation = edit.is_some();
        let check_playback = edit.as_ref().is_some_and(|(request, _, _)| matches!(
            request.destination,
            EditDestination::PasteSequence { sequence_id: None, setting: PasteSetting::Next | PasteSetting::Cancel }
        ));
        let origin = edit.as_ref().map(|(_, window, native)| NavigationOrigin {
            view: cx.entity_id(), window: *window, native: *native,
            visibility: root.read(cx).root_visibility.request_revision.load(Ordering::Acquire),
            serial: request, mount_owner: self.mount.owner_identity(), mount_generation: self.mount.generation(),
        });
        cx.spawn(async move |view, cx| {
            let loaded = cx.background_executor().spawn(async move {
                let settings = Settings::load(&path).map_err(|error| error.to_string())?;
                let leaf = Settings::launcher_hotkey_snapshot(&path).map_err(|error| error.to_string())?;
                if settings.hotkey != leaf.value { return Err("Shortcut settings changed while reading.".to_owned()); }
                if check_navigation {
                    Settings::with_exact_launcher_hotkey_snapshot(&path, &leaf, || Ok(()))?;
                }
                let playback_chords = if check_playback {
                    let chords = Settings::playback_chord_snapshot(&path).map_err(|error| error.to_string())?;
                    if chords.chords != [settings.paste_sequence.next_hotkey.clone(), settings.paste_sequence.cancel_hotkey.clone()] {
                        return Err("Playback shortcuts changed while reading.".to_owned());
                    }
                    Some(chords)
                } else { None };
                let sequences = multi_launcher::paste_sequence::SequenceStore::new(
                    profile.path().join(multi_launcher::paste_sequence::PASTE_SEQUENCES_FILE)).load().ok();
                let bindings = sequences.as_ref().map_or_else(Vec::new, |snapshot| snapshot.hotkey_bindings());
                let (routes, omissions) = super::invocation_reconfigure::validate_route_reservations(
                    &profile, &settings, &validation_document, &bindings)
                    .map(|(_, routes, omissions)| (routes, omissions)).unwrap_or_default();
                let macros = macro_source.snapshot();
                Ok(Loaded { settings, sequences, routes, omissions, macros, playback_chords })
            }).await;
            let _ = view.update(cx, |view, cx| {
                if view.request != request { return; }
                view.refreshing = false;
                if std::mem::take(&mut view.refresh_again) {
                    let retry = if origin.is_some_and(|origin| {
                        root.read(cx).root_visibility.request_revision.load(Ordering::Acquire) != origin.visibility
                            || current_foreground_identity() != Some(origin.native.identity)
                    }) { None } else { edit };
                    view.refresh(retry, cx);
                    return;
                }
                let loaded = match loaded {
                    Ok(loaded) => loaded,
                    Err(error) => {
                        view.snapshot = None;
                        view.status = Some(format!("Could not read shortcut settings: {error}"));
                        cx.notify();
                        return;
                    }
                };
                if evidence(root.read(cx)) != current_evidence
                    || root.read(cx).settings_path != settings_path
                    || match (root.read(cx).mkmacro_playback.lifetime.source.snapshot(), loaded.macros.as_ref()) {
                        (Some(current), Some(loaded)) => !Arc::ptr_eq(&current, loaded),
                        (None, None) => false,
                        _ => true,
                    }
                {
                    view.snapshot = None;
                    view.status = Some("Shortcut sources changed. Refresh to continue.".into());
                    cx.notify();
                    view.refresh(None, cx);
                    return;
                }
                #[cfg(windows)]
                let screen_draw = root.read(cx).invocation.accepted_screen_draw_receipts(
                    &loaded.settings, current_evidence.routes.as_ref().map_or(0, |(generation, ..)| *generation));
                #[cfg(not(windows))]
                let screen_draw = Vec::new();
                let sources = project(&loaded.settings, &document, &current_evidence, &loaded, &screen_draw);
                let snapshot = root.update(cx, |root, _| root.hotkey_directory_publication.publish(current_evidence.clone(), sources, loaded.macros.clone()));
                view.unique_rows.clear();
                if let Some(snapshot) = &snapshot {
                    for entry in snapshot.entries() {
                        if snapshot.identity_count(entry.source, &entry.id) == 1 {
                            view.unique_rows.insert((entry.source, entry.id.clone()));
                        }
                    }
                }
                view.row_focus.retain(|key, _| view.unique_rows.contains(key));
                view.snapshot = snapshot;
                view.publication = Some(current_evidence);
                view.status = None;
                if let Some((edit, _, _)) = edit {
                    match validate_edit_request(&edit, view.snapshot.as_ref()) {
                        Ok(destination) => {
                            root.update(cx, |root, cx| {
                                if let Some(origin) = origin {
                                    if let EditDestination::MainSettings(setting) = destination {
                                        root.directory_reveal_main(edit, setting, origin, cx);
                                    } else {
                                        view.navigation_waiting = true;
                                        root.directory_reveal_destination(edit, destination, loaded.sequences, loaded.macros, loaded.playback_chords, origin, cx);
                                    }
                                }
                            });
                        }
                        Err(error) => view.status = Some(error.into()),
                    }
                }
                cx.notify();
            });
        }).detach();
    }
}

impl Render for DirectoryView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.input.read(cx).value().to_string();
        let (jump, publisher) = self.prepare_jump(cx);
        let mut body = div().relative().id("hotkey-directory").key_context("HotkeyDirectoryPane").flex().flex_col().min_h_0().size_full().gap_2().p_4()
            .child(Label::new("Hotkey Directory"))
            .child(Label::new("Browse shortcuts and runtime status. Editing opens the owning settings."))
            .child(self.toolbar_button(ToolbarControl::Presentation, &jump, cx))
            .child(jump.filter(&self.input, cx))
            .child(div().flex().flex_wrap().gap_2().children(
                [ToolbarControl::Owner, ToolbarControl::Status, ToolbarControl::Conflicts, ToolbarControl::Refresh]
                    .into_iter().map(|control| self.toolbar_button(control, &jump, cx)),
            ))
            ;
        if let Some(status) = &self.status { body = body.child(Label::new(status.clone())); }
        if let Some(status) = self.presentation_error.as_ref().or(self.geometry_error.as_ref()) {
            body = body.child(Label::new(status.clone()));
        }
        if let Some(snapshot) = &self.snapshot {
            let publication = snapshot.publication();
            body = body.child(Label::new(format!("{} configured shortcuts", snapshot.entries().len())));
            if self.selected.as_ref().is_some_and(|key| !current_row(snapshot, key, publication)) {
                body = body.child(Label::new("The selected shortcut is no longer present. Choose a current row before editing."));
            }
            let mut rows = snapshot.entries().iter().filter(|entry| matches_filter(entry, snapshot, &query)).collect::<Vec<_>>();
            rows.sort_by(|left, right| compare_entries(left, right, self.sort));
            let cell = |width: f32| div().w(px(width)).flex_shrink_0();
            let line = || div().flex().items_center().gap_2().w(px(1040.)).flex_shrink_0();
            let mut list = div().id("directory-rows").flex().flex_col().flex_1().min_h_0().gap_2()
                .overflow_scroll().track_scroll(&self.rows_scroll)
                .child(line().children([(125., "Shortcut"), (260., "Action"), (135., "Owner"),
                    (145., "Status"), (255., "Conflict"), (70., "Edit")]
                    .into_iter().enumerate().map(|(index, (width, label))| {
                        cell(width).child(Label::new(label).id(("directory-heading", index)))
                    })));
            if rows.is_empty() { list = list.child(Label::new("No shortcuts match this search.")); }
            for (index, entry) in rows.into_iter().enumerate() {
                let key = (entry.source, entry.id.clone());
                let unique = self.unique_rows.contains(&key);
                let enabled = unique && !self.rehosting;
                let name = format!("{:?}-{}", entry.source, entry.id.as_str());
                let name = if unique { name } else { format!("duplicate-{index}-{name}") };
                let focus = self.row_focus.entry(key.clone()).or_insert_with(|| [cx.focus_handle(), cx.focus_handle()]).clone();
                let order = 6 + index as u64 * 2;
                let selected = self.selected.as_ref() == Some(&key) && unique;
                let mount = self.mount.clone();
                let action = Button::new(SharedString::from(format!("directory-select-{name}")))
                    .label(entry.action_label.clone()).selected(selected)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !view.rehosting && view.mounted(window.window_handle().window_id(), view.popout)
                            && view.mount.matches(&mount) && window.is_window_active()
                            && view.snapshot.as_ref().is_some_and(|s| current_row(s, &key, publication))
                        {
                            view.selected = Some(key.clone());
                            view.status = None;
                            cx.notify();
                        }
                    }));
                let action = jump.button(action, &format!("select-{name}"), &entry.action_label, order, &focus[0], enabled, cx);
                let request = row_edit(snapshot, entry, unique);
                let editable = enabled && request.is_some();
                let mut edit = Button::new(SharedString::from(format!("directory-edit-{name}"))).label("Edit");
                if let Some(request) = request {
                    let mount = self.mount.clone();
                    edit = edit.on_click(cx.listener(move |view, _, window, cx| {
                        if !view.rehosting && view.mounted(window.window_handle().window_id(), view.popout)
                            && view.mount.matches(&mount) && window.is_window_active()
                            && view.snapshot.as_ref().is_some_and(|s| s.publication() == publication)
                            && validate_edit_request(&request, view.snapshot.as_ref()).is_ok()
                            && let Ok(Some(native)) = checked_native_window(window)
                        {
                            view.refresh(Some((request.clone(), window.window_handle().window_id(), native)), cx);
                        }
                    }));
                }
                if !editable {
                    edit = edit.tooltip(if matches!(entry.edit.as_ref(), Some(EditDestination::ScreenDraw(_))) {
                        "Not configurable — no current editor."
                    } else {
                        "No current editable owner is available."
                    });
                }
                let edit = jump.button(edit, &format!("edit-{name}"), &format!("Edit {}", entry.action_label),
                    order + 1, &focus[1], editable, cx);
                let mut status = cell(145.).flex().flex_col().child(Label::new(status_label(entry)));
                if let Some(reason) = reason_text(entry) { status = status.child(Label::new(reason).text_sm()); }
                list = list.child(line().id(SharedString::from(format!("directory-row-{name}")))
                    .child(cell(125.).child(Label::new(entry.chord.clone().unwrap_or_else(|| "—".into()))))
                    .child(cell(260.).child(action))
                    .child(cell(135.).child(Label::new(entry.owner_label.clone())))
                    .child(status)
                    .child(cell(255.).child(Label::new(conflict_text(entry, snapshot))))
                    .child(cell(70.).child(edit)));
            }
            body = body.child(list.vertical_scrollbar(&self.rows_scroll).horizontal_scrollbar(&self.rows_scroll));
        } else {
            body = body.child(Label::new("Shortcut status is unavailable until the inventory is published."));
        }
        body.children(publisher).capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape" && event.keystroke.modifiers == Modifiers::default()
                && view.handle_escape(window, cx, event.is_held)
            {
                window.prevent_default();
                cx.stop_propagation();
            }
        }))
    }
}

impl RootWindow {
    fn cancel_directory_navigation(origin: NavigationOrigin, cx: &mut Context<Self>) {
        let root = cx.weak_entity();
        cx.defer(move |cx| {
            if let Some(root) = root.upgrade() {
                root.update(cx, |root, cx| root.complete_directory_navigation(origin, cx));
            }
        });
    }

    fn complete_directory_navigation(&mut self, origin: NavigationOrigin, cx: &mut Context<Self>) {
        let Some(view) = self.hotkey_directory.as_ref() else { return; };
        if view.entity_id() != origin.view { return; }
        view.update(cx, |view, cx| {
            if view.request != origin.serial { return; }
            view.navigation_waiting = false;
            view.pending_watch.take();
            if std::mem::take(&mut view.refresh_again) {
                let view = view.root.clone();
                cx.defer(move |cx| {
                    let Some(root) = view.upgrade() else { return; };
                    let directory = root.read(cx).hotkey_directory.clone();
                    if let Some(directory) = directory {
                        directory.update(cx, |view, cx| {
                            if view.request == origin.serial { view.refresh(None, cx); }
                        });
                    }
                });
            }
        });
    }

    fn directory_request_current(
        &self, request: &HotkeyDirectoryEditRequest, origin: NavigationOrigin, cx: &App,
    ) -> bool {
        let current = evidence(self);
        !self.restart_admission.is_fenced()
            && self.root_visibility.request_revision.load(Ordering::Acquire) == origin.visibility
            && self.hotkey_directory.as_ref().is_some_and(|view| {
                let same_view = view.entity_id() == origin.view;
                let view = view.read(cx);
                navigation_current(origin.serial, view.request, same_view, view.host.window_id() == origin.window)
                    && view.open && !view.rehosting
                    && navigation_mount_current(origin.mount_owner, origin.mount_generation, &view.mount)
                    && view.native == Some(origin.native)
                    && view.publication.as_ref() == Some(&current)
                    && self.hotkey_directory_publication.evidence.as_ref() == Some(&current)
                    && validate_edit_request(request, view.snapshot.as_ref()).is_ok()
            })
    }

    fn directory_reveal_destination(
        &mut self, request: HotkeyDirectoryEditRequest, destination: EditDestination,
        sequences: Option<multi_launcher::paste_sequence::SequenceSnapshot>,
        macros: Option<Arc<multi_launcher::mkmacro::MkMacroDocument>>,
        playback: Option<multi_launcher::settings::PlaybackChordSnapshot>,
        origin: NavigationOrigin, cx: &mut Context<Self>,
    ) {
        let source = match &destination {
            EditDestination::PasteSequence { sequence_id: Some(_), setting: PasteSetting::Start } =>
                sequences.clone().map(|snapshot| DirectorySourceCheck::Sequence(
                    self.app_data_root.path().join(multi_launcher::paste_sequence::PASTE_SEQUENCES_FILE), snapshot)),
            EditDestination::PasteSequence { sequence_id: None, setting: PasteSetting::Next | PasteSetting::Cancel } =>
                playback.map(|snapshot| DirectorySourceCheck::Playback(self.settings_path.clone().into(), snapshot)),
            EditDestination::MacroPlayback { .. } | EditDestination::MacroRecorder(_) =>
                macros.clone().map(DirectorySourceCheck::Macro),
            _ => Some(DirectorySourceCheck::Runtime),
        };
        let Some(source) = source else {
            Self::cancel_directory_navigation(origin, cx);
            return;
        };
        cx.spawn(async move |root, cx| {
            let check = source.clone();
            let checked = cx.background_executor().spawn(async move { check.verify_disk() }).await;
            let Some(root) = root.upgrade() else { return; };
            root.update(cx, |root, cx| {
                if checked.is_err() || !source.current(root)
                    || !root.directory_request_current(&request, origin, cx)
                    || current_foreground_identity() != Some(origin.native.identity)
                {
                    if let Err(error) = checked { root.restart_status = Some(error.into()); cx.notify(); }
                    Self::cancel_directory_navigation(origin, cx);
                    return;
                }
                root.directory_open_verified_destination(request, destination, sequences, macros, source, origin, cx);
            });
        }).detach();
    }

    fn directory_open_verified_destination(
        &mut self, request: HotkeyDirectoryEditRequest, destination: EditDestination,
        sequences: Option<multi_launcher::paste_sequence::SequenceSnapshot>,
        macros: Option<Arc<multi_launcher::mkmacro::MkMacroDocument>>,
        source: DirectorySourceCheck, origin: NavigationOrigin, cx: &mut Context<Self>,
    ) {
        let Some(host) = self.root_window else {
            Self::cancel_directory_navigation(origin, cx);
            return;
        };
        let root = cx.entity();
        cx.defer(move |cx| {
            let _ = host.update(cx, |_, window, cx| {
                root.update(cx, |root, cx| {
                    if !source.current(root) || !root.directory_request_current(&request, origin, cx)
                        || current_foreground_identity() != Some(origin.native.identity)
                        || window.has_active_dialog(cx) || window.has_active_prompt()
                    {
                        Self::cancel_directory_navigation(origin, cx);
                        return;
                    }
                    let target = match destination {
                        EditDestination::PasteSequence { sequence_id: None, setting: setting @ (PasteSetting::Next | PasteSetting::Cancel) } =>
                            Some(DirectoryTarget::Settings(setting)),
                        EditDestination::PasteSequence { sequence_id: Some(id), setting: PasteSetting::Start } => {
                            let Some(snapshot) = sequences else { Self::cancel_directory_navigation(origin, cx); return; };
                            let Some(sequence_id) = snapshot.sequences().iter().find(|s| s.id.get() == id).map(|s| s.id) else { Self::cancel_directory_navigation(origin, cx); return; };
                            let revision = snapshot.revision();
                            if revision != request.source_revision { Self::cancel_directory_navigation(origin, cx); return; }
                            if !root.paste_sequences.as_ref().is_some_and(|v| v.read(cx).open) {
                                root.open_directory_paste(snapshot, window, cx);
                            }
                            root.paste_sequences.clone().map(|v| DirectoryTarget::Paste(v, sequence_id, revision))
                        }
                        EditDestination::MacroPlayback { macro_id } => {
                            let Some(document) = macros else { Self::cancel_directory_navigation(origin, cx); return; };
                            if !root.mkmacro.as_ref().is_some_and(|v| v.read(cx).open) {
                                root.open_mkmacro(window, cx);
                            }
                            root.mkmacro.clone().map(|v| DirectoryTarget::Macro(v, macro_id, document))
                        }
                        EditDestination::MacroRecorder(setting) => {
                            let Some(document) = macros else { Self::cancel_directory_navigation(origin, cx); return; };
                            if !root.mkmacro.as_ref().is_some_and(|v| v.read(cx).open) {
                                root.open_mkmacro(window, cx);
                            }
                            root.mkmacro.clone().map(|v| DirectoryTarget::Recorder(v, setting, document))
                        }
                        EditDestination::RadialShortcut { menu_id, cell_id, shortcut_id } => {
                            if root.radial_designer.is_none() { root.open_radial_designer(false, cx); }
                            root.radial_designer.as_ref().map(|(_, v)| DirectoryTarget::Shortcut(
                                v.clone(), request.source_revision, menu_id, cell_id, shortcut_id))
                        }
                        EditDestination::RadialTrigger { menu_id, trigger_id } => {
                            if root.radial_designer.is_none() { root.open_radial_designer(false, cx); }
                            root.radial_designer.as_ref().map(|(_, view)| DirectoryTarget::Trigger(
                                view.clone(), request.source_revision, menu_id, trigger_id))
                        }
                        EditDestination::GestureBinding { publication, gesture_index, binding_index } => {
                            if !root.gesture_editor.as_ref().is_some_and(|v| v.read(cx).open) {
                                root.open_gesture_editor(false, window, cx);
                            }
                            root.gesture_editor.clone().map(|v| DirectoryTarget::Gesture(
                                v, publication, request.entry_id.clone(), gesture_index as usize, binding_index as usize))
                        }
                        _ => None,
                    };
                    let Some(target) = target else {
                        root.restart_status = Some("This shortcut has no available GPUI editor.".into());
                        Self::cancel_directory_navigation(origin, cx);
                        cx.notify();
                        return;
                    };
                    let Some(host) = target.host(root, cx) else { Self::cancel_directory_navigation(origin, cx); return; };
                    let mount = target.mount(cx);
                    let root = cx.weak_entity();
                    cx.defer(move |cx| {
                        let fallback = root.clone();
                        let updated = host.update(cx, |_, window, cx| {
                            let Ok(Some(native)) = checked_native_window(window) else {
                                if let Some(root) = root.upgrade() {
                                    root.update(cx, |root, cx| root.complete_directory_navigation(origin, cx));
                                }
                                return;
                            };
                            let delivery = DirectoryDelivery { root, target, request, origin, mount, host, native, source, sequence_receipt: None };
                            let foreground = current_foreground_identity();
                            if !directory_activation_allowed(
                                delivery.current(window, cx) && !window.has_active_dialog(cx) && !window.has_active_prompt(),
                                foreground, origin.native.identity, native.identity,
                            ) {
                                if let Some(root) = delivery.root.upgrade() {
                                    root.update(cx, |root, cx| root.complete_directory_navigation(origin, cx));
                                }
                                return;
                            }
                            if foreground != Some(native.identity) {
                                if activate_native_window(native).is_err() {
                                    if let Some(root) = delivery.root.upgrade() {
                                        root.update(cx, |root, cx| root.complete_directory_navigation(origin, cx));
                                    }
                                    return;
                                }
                            }
                            delivery.resume(cx);
                        });
                        if updated.is_err() && let Some(root) = fallback.upgrade() {
                            root.update(cx, |root, cx| root.complete_directory_navigation(origin, cx));
                        }
                    });
                });
            });
        });
    }

    pub(super) fn refresh_hotkey_directory(&mut self, cx: &mut Context<Self>) {
        let root = cx.weak_entity();
        cx.defer(move |cx| {
            let Some(root) = root.upgrade() else { return; };
            let (current, directory) = {
                let root = root.read(cx);
                (evidence(root), root.hotkey_directory.clone())
            };
            if let Some(directory) = directory {
                directory.update(cx, |view, cx| {
                if preserve_directory_navigation(view.navigation_waiting, view.publication.as_ref() == Some(&current)) {
                    view.refresh_again = true;
                } else if !view.refreshing {
                    view.refresh(None, cx);
                } else {
                    view.refresh_again = true;
                }
                });
            }
        });
    }
    pub(super) fn open_hotkey_directory(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced() { return; }
        if let Some(view) = self.hotkey_directory.clone().filter(|view| view.read(cx).open) {
            if view.read(cx).popout {
                self.reveal_hosted_popup::<DirectoryView>(window, cx);
            } else if let Some(mount) = self.sync_hotkey_directory_workspace_mount(cx) {
                self.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
            }
            return;
        }
        if self.hotkey_directory_popup.is_some() || !self.hotkey_directory_retiring.is_empty() { return; }
        let root = cx.weak_entity();
        let view = cx.new(|cx| DirectoryView::new(root, window, cx));
        self.hotkey_directory = Some(view.clone());
        if let Some(mount) = self.sync_hotkey_directory_workspace_mount(cx) {
            self.raise_floating_workspace_window(FLOATING_KEY, mount, window, cx);
        }
        let remember_popout = UtilityToolKey::parse("hotkey-directory").ok().is_some_and(|key|
            self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout));
        cx.defer(move |cx| {
            view.update(cx, |view, cx| {
                if !view.open { return; }
                view.refresh(None, cx);
                if remember_popout { view.request_rehost(true, true, cx); }
            });
        });
        cx.notify();
    }
    fn directory_reveal_main(
        &mut self, request: HotkeyDirectoryEditRequest, setting: MainSetting,
        origin: NavigationOrigin, cx: &mut Context<Self>
    ) {
        let Some(host) = self.root_window else { return; };
        let root = cx.entity();
        // Deliver on the actual Settings host after releasing the directory lease.
        cx.defer(move |cx| {
            let _ = host.update(cx, |_, window, cx| {
                root.update(cx, |root, cx| {
                    if root.restart_admission.is_fenced()
                        || root.root_visibility.request_revision.load(Ordering::Acquire) != origin.visibility
                        || current_foreground_identity() != Some(origin.native.identity)
                        || root.settings_hotkey.as_ref().is_some_and(|view| view.read(cx).busy())
                    { return; }
                    let current = evidence(root);
                    let valid = root.directory_request_current(&request, origin, cx)
                        && root.hotkey_directory.as_ref().is_some_and(|view| {
                        let view = view.read(cx);
                        view.publication.as_ref() == Some(&current)
                            && validate_edit_request(&request, view.snapshot.as_ref())
                                == Ok(EditDestination::MainSettings(setting))
                    });
                    if !valid { return; }
                    if root.settings_editor.shell_receipt().is_some_and(|shell|
                        shell.presentation == settings_editor::SettingsPresentation::Popout) {
                        root.restart_status = Some("Settings is open in its own window. Use its Hotkeys section to edit the launcher shortcut.".into());
                        cx.notify();
                        return;
                    }
                    if !root.open_settings_editor(window, cx, settings_editor::SettingsOpenOrigin::Menu, None) { return; }
                    let section = settings_editor::MainSection::Hotkeys;
                    root.settings_editor.reveal_section(section);
                    if let Some(item) = section.scroll_item(|section| root.settings_section_present(section)) {
                        root.settings_panel_scroll.scroll_to_top_of_item(item);
                    }
                    let shortcut = match setting {
                        MainSetting::Launcher => None,
                        MainSetting::Quit => Some(multi_launcher::settings::StockShortcut::Quit),
                        MainSetting::Help => Some(multi_launcher::settings::StockShortcut::QuickHelp),
                        MainSetting::RecordingStop => Some(multi_launcher::settings::StockShortcut::RecordingStop),
                    };
                    if let Some(view) = root.settings_hotkey.clone() {
                        window.on_next_frame(move |window, cx| {
                            view.update(cx, |view, cx| {
                                if view.select_stock(shortcut, true, cx) { view.focus_control(window, cx); }
                            });
                        });
                    }
                    if let Some(native) = root.native_window {
                        let _ = activate_native_window(native);
                    }
                    window.refresh();
                    cx.notify();
                });
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{directory_activation_allowed, navigation_current, navigation_mount_current, preserve_directory_navigation, project, DirectorySourceCheck, Evidence, ForegroundIdentity, Loaded, MacroReceipts, Publisher};
    use std::sync::Arc;
    use super::super::utility_mount::MountOwner;
    use multi_launcher::hotkey::{parse_hotkey, directory::{Source, SourceSnapshot, Status}};
    use multi_launcher::settings::Settings;

    #[::core::prelude::v1::test]
    fn toolbar_identifies_one_current_sort_and_distinct_jump_targets() {
        use super::{DirectorySort, ToolbarControl};
        use std::collections::HashSet;

        let controls = ToolbarControl::ALL;
        assert_eq!(controls.iter().map(|control| control.name()).collect::<HashSet<_>>().len(), controls.len());
        assert_eq!(controls.iter().map(|control| control.element_id()).collect::<HashSet<_>>().len(), controls.len());
        assert_eq!(controls.iter().map(|control| control.order()).collect::<HashSet<_>>().len(), controls.len());
        for sort in [DirectorySort::Owner, DirectorySort::Status, DirectorySort::Conflicts] {
            let selected: Vec<_> = controls.into_iter().filter(|control| control.selected(sort) == Some(true)).collect();
            assert_eq!(selected.len(), 1);
            assert_eq!(selected[0].sort(), Some(sort));
        }
        assert_eq!(ToolbarControl::Refresh.selected(DirectorySort::Owner), None);
        assert_eq!(ToolbarControl::Presentation.selected(DirectorySort::Owner), None);
    }

    #[::core::prelude::v1::test]
    fn refresh_cannot_interrupt_a_pending_read_or_navigation() {
        use super::ToolbarControl;
        assert!(ToolbarControl::Refresh.available(false, false));
        assert!(!ToolbarControl::Refresh.available(true, false));
        assert!(!ToolbarControl::Refresh.available(false, true));
        assert!(!ToolbarControl::Refresh.available(true, true));
        assert!(ToolbarControl::Status.available(true, true));
    }

    #[::core::prelude::v1::test]
    fn directory_selection_tracks_source_and_id_and_rejects_retired_or_ambiguous_rows() {
        use multi_launcher::hotkey::directory::{Candidate, CandidateState, EditDestination, EntryId, MainSetting, Owner, RouteKind, Scope, Snapshot};
        let key = (Source::MainSettings, EntryId::new("shared"));
        let candidate = Candidate {
            id: key.1.clone(), owner: Owner::Launcher, owner_label: "Launcher".into(),
            action_label: "Launch".into(), chord: Some("Ctrl+K".into()), route: RouteKind::LegacyPolling,
            scope: Scope::ProcessWide, source_revision: 3, expected_runtime_generation: None,
            state: CandidateState::Configured, reason: None,
            edit: Some(EditDestination::MainSettings(MainSetting::Launcher)),
        };
        let source = |kind, rows| SourceSnapshot::new(kind, 3, rows, vec![]);
        let mut read_only = candidate.clone();
        read_only.edit = None;
        let other = source(Source::Macros, vec![read_only]);
        let snapshot = Snapshot::from_sources(4, vec![other.clone(), source(key.0, vec![candidate.clone()])]);
        assert!(super::current_row(&snapshot, &key, 4));
        assert!(!super::current_row(&snapshot, &key, 3));
        for row in snapshot.entries() {
            assert_eq!(super::row_edit(&snapshot, row, true).is_some(), row.source == key.0);
        }
        let removed = Snapshot::from_sources(5, vec![other]);
        assert!(!super::current_row(&removed, &key, 5));
        let duplicate = Snapshot::from_sources(6, vec![source(key.0, vec![candidate.clone(), candidate])]);
        assert!(!super::current_row(&duplicate, &key, 6));
        assert!(super::row_edit(&duplicate, &duplicate.entries()[0], false).is_none());
    }

    #[test]
    fn automatic_refresh_preserves_only_current_navigation() {
        assert!(preserve_directory_navigation(true, true));
        assert!(!preserve_directory_navigation(true, false));
        assert!(!preserve_directory_navigation(false, true));
        assert!(!preserve_directory_navigation(false, false));
    }

    #[test]
    fn activation_requires_current_receipt_and_authorized_foreground() {
        let origin = ForegroundIdentity { hwnd: 1, process_id: 2, thread_id: 3 };
        let destination = ForegroundIdentity { hwnd: 4, ..origin };
        let other = ForegroundIdentity { hwnd: 5, ..origin };
        assert!(directory_activation_allowed(true, Some(origin), origin, destination));
        assert!(directory_activation_allowed(true, Some(destination), origin, destination));
        assert!(!directory_activation_allowed(false, Some(origin), origin, destination));
        assert!(!directory_activation_allowed(true, Some(other), origin, destination));
        assert!(!directory_activation_allowed(true, None, origin, destination));
    }

    #[test]
    fn source_checks_reject_changed_sequence_and_playback_documents() {
        use multi_launcher::paste_sequence::{SequenceDraft, SequenceStore, Step};
        let dir = tempfile::tempdir().unwrap();
        let sequence_path = dir.path().join("sequences.json");
        let store = SequenceStore::new(&sequence_path);
        let mut snapshot = store.load().unwrap();
        let source = DirectorySourceCheck::Sequence(sequence_path, snapshot.clone());
        assert!(source.verify_disk().is_ok());
        snapshot.upsert(SequenceDraft::new("Saved", vec![Step::LiteralText { text: "fixture".into() }])).unwrap();
        store.commit(&mut snapshot).unwrap();
        assert!(source.verify_disk().is_err());

        let settings_path = dir.path().join("settings.json");
        let chords = Settings::playback_chord_snapshot(&settings_path).unwrap();
        let source = DirectorySourceCheck::Playback(settings_path.clone(), chords);
        assert!(source.verify_disk().is_ok());
        std::fs::write(settings_path, r#"{"paste_sequence":{"next_hotkey":"F8"}}"#).unwrap();
        assert!(source.verify_disk().is_err());
    }

    #[test]
    fn replaced_directory_cannot_deliver_an_old_navigation() {
        assert!(navigation_current(4, 4, true, true));
        assert!(!navigation_current(4, 5, true, true));
        assert!(!navigation_current(4, 4, false, true));
        assert!(!navigation_current(4, 4, true, false));
    }

    #[test]
    fn directory_rehost_and_rollback_revoke_each_previous_navigation() {
        let owner = MountOwner::default();
        let other = MountOwner::default();
        let docked = owner.attach();
        let id = docked.owner_identity();
        let generation = docked.generation();
        assert!(navigation_mount_current(id, generation, &docked));
        assert!(!navigation_mount_current(id, generation, &other.attach()));
        let popout = owner.attach();
        assert!(!navigation_mount_current(id, generation, &docked));
        assert!(!navigation_mount_current(id, generation, &popout));
        let restored = owner.attach();
        assert!(!navigation_mount_current(id, popout.generation(), &popout));
        assert!(navigation_mount_current(id, restored.generation(), &restored));
        owner.retire();
        assert!(!navigation_mount_current(id, restored.generation(), &restored));
    }

    #[test]
    fn publication_requires_exact_live_launcher_and_replaces_stale_evidence() {
        let hotkey = parse_hotkey("F2").unwrap();
        let mut settings = Settings::default();
        settings.hotkey = Some("F2".into());
        settings.radial.enabled = false;
        let document = multi_launcher::radial::model::RadialDocument::starter();
        let gestures = SourceSnapshot::new(Source::MouseGestures, 1, Vec::new(), Vec::new());
        let mut evidence = Evidence {
            radial_revision: document.revision.0,
            routes: Some((7, None, vec![hotkey])),
            related: Vec::new(),
            recording_stop: None,
            playback: None,
            gestures,
            playback_pending: false,
            launcher_pending: None,
            radial: None,
            macros: MacroReceipts(Vec::new()),
        };
        let loaded = Loaded {
            settings: settings.clone(), sequences: None, routes: Vec::new(),
            omissions: Vec::new(), macros: None, playback_chords: None,
        };
        let mut publisher = Publisher::default();
        let sources = project(&settings, &document, &evidence, &loaded, &[]);
        let current = publisher.publish(evidence.clone(), sources, None).unwrap();
        assert_eq!(current.entries().iter().find(|entry| entry.id.as_str() == "main.launcher").unwrap().status,
            Status::Active { generation: 7 });
        evidence.routes = Some((8, None, vec![parse_hotkey("F3").unwrap()]));
        let sources = project(&settings, &document, &evidence, &loaded, &[]);
        let changed = publisher.publish(evidence.clone(), sources, None).unwrap();
        assert_eq!(changed.entries().iter().find(|entry| entry.id.as_str() == "main.launcher").unwrap().status, Status::Unknown);
        assert_ne!(current.publication(), changed.publication());
        evidence.routes = None;
        let sources = project(&settings, &document, &evidence, &loaded, &[]);
        let missing = publisher.publish(evidence, sources, None).unwrap();
        assert_eq!(missing.entries().iter().find(|entry| entry.id.as_str() == "main.launcher").unwrap().status, Status::Unknown);
    }

    #[test]
    fn macro_receipts_require_the_exact_published_document() {
        use multi_launcher::mkmacro::hotkeys::{MacroHotkeyAction, MacroHotkeyReceipt, MacroHotkeyRoute, MacroRouteState};
        use multi_launcher::mkmacro::recorder_hotkeys::RecorderControlAction;
        let settings = Settings::default();
        let document = multi_launcher::radial::model::RadialDocument::starter();
        let macros = Arc::new(multi_launcher::mkmacro::MkMacroDocument::default());
        let chord = multi_launcher::mkmacro::hotkeys::canonical_hotkey(&macros.settings.record_toggle_hotkey);
        let receipt = MacroHotkeyReceipt {
            document: macros.clone(), generation: 17,
            routes: vec![MacroHotkeyRoute {
                action: MacroHotkeyAction::Recorder(RecorderControlAction::Toggle),
                chord: Some(chord), state: MacroRouteState::Active,
            }].into(),
        };
        let evidence = Evidence {
            radial_revision: document.revision.0, routes: None, related: Vec::new(), recording_stop: None,
            playback: None, gestures: SourceSnapshot::new(Source::MouseGestures, 1, Vec::new(), Vec::new()),
            playback_pending: false, launcher_pending: None, radial: None, macros: MacroReceipts(vec![receipt]),
        };
        let mut loaded = Loaded {
            settings: settings.clone(), sequences: None, routes: Vec::new(), omissions: Vec::new(),
            macros: Some(macros.clone()), playback_chords: None,
        };
        let mut publisher = Publisher::default();
        let sources = project(&settings, &document, &evidence, &loaded, &[]);
        let active = publisher.publish(evidence.clone(), sources, loaded.macros.clone()).unwrap();
        assert_eq!(active.entries().iter().find(|entry| entry.id.as_str() == "macro.recorder.toggle").unwrap().status,
            Status::Active { generation: 17 });
        loaded.macros = Some(Arc::new((*macros).clone()));
        let sources = project(&settings, &document, &evidence, &loaded, &[]);
        let replaced = publisher.publish(evidence.clone(), sources, loaded.macros.clone()).unwrap();
        assert_ne!(replaced.entries().iter().find(|entry| entry.id.as_str() == "macro.recorder.toggle").unwrap().status,
            Status::Active { generation: 17 });
    }

    #[test]
    fn screen_draw_receipts_require_matching_source_and_chord() {
        use multi_launcher::screen_draw::ScreenDrawGlobalRoutes;
        let mut settings = Settings::default();
        settings.plugin_settings.insert("screen_draw".into(), serde_json::json!({"launch_hotkey": "Alt+F11"}));
        let document = multi_launcher::radial::model::RadialDocument::starter();
        let evidence = Evidence {
            radial_revision: document.revision.0, routes: Some((7, None, Vec::new())),
            related: Vec::new(), recording_stop: None, playback: None,
            gestures: SourceSnapshot::new(Source::MouseGestures, 1, Vec::new(), Vec::new()),
            playback_pending: false, launcher_pending: None, radial: None, macros: MacroReceipts(Vec::new()),
        };
        let loaded = Loaded { settings: settings.clone(), sequences: None, routes: Vec::new(),
            omissions: Vec::new(), macros: None, playback_chords: None };
        let routes = ScreenDrawGlobalRoutes::from_settings(&settings);
        let mut receipts = routes.applied_receipts(&routes.bindings(), 7, 9);
        let mut publisher = Publisher::default();
        let sources = project(&settings, &document, &evidence, &loaded, &receipts);
        let active = publisher.publish(evidence.clone(), sources, None).unwrap();
        assert_eq!(active.entries().iter().find(|entry| entry.id.as_str() == "screen_draw.launch").unwrap().status,
            Status::Active { generation: 9 });
        receipts[0].source_revision = 6;
        let sources = project(&settings, &document, &evidence, &loaded, &receipts);
        let stale = publisher.publish(evidence, sources, None).unwrap();
        assert_ne!(stale.entries().iter().find(|entry| entry.id.as_str() == "screen_draw.launch").unwrap().status,
            Status::Active { generation: 9 });
    }

    #[test]
    fn disabled_global_radial_inputs_do_not_reuse_an_old_receipt() {
        use multi_launcher::radial::{item_input::compile_item_inputs, model::{
            ClickGesture, ItemShortcut, ShortcutId, TriggerScope,
        }};
        let mut document = multi_launcher::radial::model::RadialDocument::starter();
        document.menus[0].rings[0].cells[0].shortcuts.push(ItemShortcut {
            id: ShortcutId::new("global-test"), chord: "Ctrl+K".into(),
            gesture: ClickGesture::Secondary, scope: TriggerScope::Global,
        });
        let document = Arc::new(document);
        let items = compile_item_inputs(&document, true, &[]);
        let mut settings = Settings::default();
        settings.radial.enabled = true;
        settings.radial.global_item_inputs = false;
        let evidence = Evidence {
            radial_revision: document.revision.0, routes: Some((7, None, Vec::new())),
            related: Vec::new(), recording_stop: None, playback: None,
            gestures: SourceSnapshot::new(Source::MouseGestures, 1, Vec::new(), Vec::new()),
            playback_pending: false, launcher_pending: None,
            radial: Some((11, document.clone(), items, Vec::new())), macros: MacroReceipts(Vec::new()),
        };
        let loaded = Loaded { settings: settings.clone(), sequences: None, routes: Vec::new(),
            omissions: Vec::new(), macros: None, playback_chords: None };
        let mut publisher = Publisher::default();
        let sources = project(&settings, &document, &evidence, &loaded, &[]);
        let snapshot = publisher.publish(evidence.clone(), sources, None).unwrap();
        assert_eq!(snapshot.entries().iter().find(|entry| entry.id.as_str() == "radial.shortcut.global-test").unwrap().status,
            Status::Disabled);
        settings.radial.global_item_inputs = true;
        let sources = project(&settings, &document, &evidence, &loaded, &[]);
        let enabled = publisher.publish(evidence, sources, None).unwrap();
        assert_eq!(enabled.entries().iter().find(|entry| entry.id.as_str() == "radial.shortcut.global-test").unwrap().status,
            Status::Active { generation: 11 });
    }
}
