//! Retained, read-only directory. Navigation never executes a shortcut.
use super::*;
use multi_launcher::hotkey::directory::{
    AppliedRouteReceipt, Candidate, CandidateState, EditDestination, EntryId, MainSetting,
    Owner, Reason, RouteKind, Scope, Snapshot, Source, SourceSnapshot,
};
use multi_launcher::hotkey::directory_view::{
    compare_entries, conflict_text, entry_is_editable, matches_filter, reason_text, status_label,
    validate_edit_request, DirectorySort, HotkeyDirectoryEditRequest,
};
use multi_launcher::settings::Settings;

#[derive(Clone, Copy)]
struct NavigationOrigin {
    view: EntityId,
    window: WindowId,
    native: NativeWindow,
    visibility: u64,
    serial: u64,
}

fn navigation_current(serial: u64, current: u64, same_view: bool, same_window: bool) -> bool {
    serial == current && same_view && same_window
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Publication {
    chords: [Option<String>; 4],
    launcher: Option<(u64, Hotkey)>,
    help: Option<Hotkey>,
    shared: bool,
}

fn publication(settings: &Settings, invocation: &Arc<invocation::Owner>) -> Publication {
    #[cfg(windows)]
    let active = invocation.turn().filter(|turn| turn.current())
        .and_then(|_| invocation.active_routes())
        .filter(|(generation, _, _)| invocation.turn().is_some_and(|turn|
            turn.current() && turn.generation() == *generation));
    #[cfg(not(windows))]
    let active: Option<(u64, Hotkey, Option<Hotkey>)> = { let _ = invocation; None };
    #[cfg(windows)]
    let shared = invocation.shared_launcher();
    #[cfg(not(windows))]
    let shared = false;
    Publication {
        chords: [
            Some(settings.hotkey.as_deref().unwrap_or("F2").to_owned()),
            settings.quit_hotkey.clone(),
            settings.help_hotkey.clone(),
            settings.recording_stop_hotkey.clone(),
        ],
        launcher: active.map(|(generation, launcher, _)| (generation, launcher)),
        help: active.and_then(|(_, _, help)| help),
        shared,
    }
}

fn snapshot(publication: &Publication, revision: u64) -> Snapshot {
    let mut candidates = Vec::new();
    let mut receipts = Vec::new();
    for (index, (id, label, setting)) in [
        ("main.launcher", "Toggle launcher", MainSetting::Launcher),
        ("main.quit", "Quit launcher", MainSetting::Quit),
        ("main.help", "Open launcher help", MainSetting::Help),
        ("main.recording_stop", "Stop and save recording", MainSetting::RecordingStop),
    ].into_iter().enumerate() {
        let chord = publication.chords[index].as_ref().map(|s| s.trim().to_owned());
        let parsed = chord.as_deref().and_then(parse_hotkey);
        let generation = match setting {
            MainSetting::Launcher => publication.launcher
                .filter(|(_, active)| Some(*active) == parsed).map(|(g, _)| g),
            MainSetting::Help => publication.launcher
                .filter(|_| publication.help == parsed && parsed.is_some()).map(|(g, _)| g),
            _ => None,
        };
        let (state, reason) = if chord.is_none() {
            (CandidateState::Disabled, None)
        } else if parsed.is_none() {
            (CandidateState::Invalid, Some(Reason::InvalidChord))
        } else {
            (CandidateState::Configured, generation.is_none().then_some(Reason::RouteNotAcknowledged))
        };
        if let (Some(generation), Some(chord)) = (generation, chord.as_ref()) {
            receipts.push(AppliedRouteReceipt {
                id: EntryId::new(id), chord: chord.clone(), source_revision: revision, generation,
            });
        }
        candidates.push(Candidate {
            id: EntryId::new(id), owner: Owner::Launcher, owner_label: "Launcher".into(),
            action_label: label.into(), chord,
            route: if publication.shared && setting == MainSetting::Launcher {
                RouteKind::SharedHook
            } else { RouteKind::LegacyPolling },
            scope: Scope::ProcessWide, source_revision: revision,
            expected_runtime_generation: generation, state, reason,
            // The current GPUI Settings owner exposes the launcher hotkey editor.
            edit: (setting == MainSetting::Launcher).then_some(EditDestination::MainSettings(setting)),
        });
    }
    Snapshot::from_sources(revision, vec![SourceSnapshot::new(Source::MainSettings, revision, candidates, receipts)])
}

pub(super) struct DirectoryView {
    root: WeakEntity<RootWindow>,
    input: Entity<InputState>,
    _subscription: Subscription,
    sort: DirectorySort,
    publication: Option<Publication>,
    snapshot: Option<Snapshot>,
    revision: u64,
    request: u64,
    status: Option<String>,
}

impl DirectoryView {
    fn new(root: WeakEntity<RootWindow>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Search shortcuts"));
        let subscription = cx.subscribe(&input, |_: &mut Self, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        });
        Self { root, input, _subscription: subscription, sort: DirectorySort::Owner,
            publication: None, snapshot: None, revision: 0, request: 0, status: None }
    }

    fn refresh(&mut self, edit: Option<(HotkeyDirectoryEditRequest, WindowId, NativeWindow)>, cx: &mut Context<Self>) {
        self.request = self.request.wrapping_add(1);
        let request = self.request;
        let Some(root) = self.root.upgrade() else { return; };
        let path = root.read(cx).settings_path.clone();
        let origin = edit.as_ref().map(|(_, window, native)| NavigationOrigin {
            view: cx.entity_id(), window: *window, native: *native,
            visibility: root.read(cx).root_visibility.request_revision.load(Ordering::Acquire),
            serial: request,
        });
        let check_navigation = edit.is_some();
        cx.spawn(async move |view, cx| {
            let loaded = cx.background_executor().spawn(async move {
                let settings = Settings::load(&path).map_err(|error| error.to_string())?;
                let leaf = Settings::launcher_hotkey_snapshot(&path).map_err(|error| error.to_string())?;
                if settings.hotkey != leaf.value { return Err("Shortcut settings changed while reading.".to_owned()); }
                if check_navigation {
                    Settings::with_exact_launcher_hotkey_snapshot(&path, &leaf, || Ok(()))?;
                }
                Ok(settings)
            }).await;
            let _ = view.update(cx, |view, cx| {
                if view.request != request { return; }
                let settings = match loaded {
                    Ok(settings) => settings,
                    Err(error) => {
                        view.snapshot = None;
                        view.status = Some(format!("Could not read shortcut settings: {error}"));
                        cx.notify();
                        return;
                    }
                };
                let current = publication(&settings, &root.read(cx).invocation);
                if view.publication.as_ref() != Some(&current) || view.snapshot.is_none() {
                    view.revision = view.revision.wrapping_add(1).max(1);
                    view.snapshot = Some(snapshot(&current, view.revision));
                    view.publication = Some(current);
                }
                view.status = None;
                if let Some((edit, _, _)) = edit {
                    match validate_edit_request(&edit, view.snapshot.as_ref()) {
                        Ok(EditDestination::MainSettings(MainSetting::Launcher)) => {
                            root.update(cx, |root, cx| {
                                if let Some(origin) = origin {
                                    root.directory_reveal_launcher(edit, settings, origin, cx);
                                }
                            });
                        }
                        Ok(_) => view.status = Some("This shortcut has no current GPUI editor.".into()),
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
        let mut body = div().id("hotkey-directory").flex().flex_col().gap_2().p_4()
            .child(Label::new("Hotkey Directory"))
            .child(Label::new("Browse shortcuts and runtime status. Editing opens the owning settings."))
            .child(Input::new(&self.input).aria_label("Search shortcuts"))
            .child(div().flex().gap_2()
                .child(Button::new("directory-owner").label("Owner").on_click(cx.listener(|view, _, _, cx| { view.sort = DirectorySort::Owner; cx.notify(); })))
                .child(Button::new("directory-status").label("Status").on_click(cx.listener(|view, _, _, cx| { view.sort = DirectorySort::Status; cx.notify(); })))
                .child(Button::new("directory-conflicts").label("Conflicts first").on_click(cx.listener(|view, _, _, cx| { view.sort = DirectorySort::Conflicts; cx.notify(); })))
                .child(Button::new("directory-refresh").label("Refresh").on_click(cx.listener(|view, _, _, cx| view.refresh(None, cx)))))
            .child(Label::new("Only the launcher settings source is currently available in GPUI."));
        if let Some(status) = &self.status { body = body.child(Label::new(status.clone())); }
        if let Some(snapshot) = &self.snapshot {
            let mut rows = snapshot.entries().iter().filter(|entry| matches_filter(entry, snapshot, &query)).collect::<Vec<_>>();
            rows.sort_by(|left, right| compare_entries(left, right, self.sort));
            let mut list = div().id("directory-rows").flex().flex_col().gap_2().overflow_y_scroll();
            if rows.is_empty() { list = list.child(Label::new("No shortcuts match this search.")); }
            for entry in rows {
                let request = snapshot.source_revision(entry.source).zip(entry.edit.clone()).map(|(source_publication_revision, destination)| HotkeyDirectoryEditRequest {
                    publication: snapshot.publication(), source: entry.source, entry_id: entry.id.clone(),
                    source_publication_revision, source_revision: entry.source_revision, owner: entry.owner, destination,
                });
                let detail = format!("{} · {} · {} · {}", entry.chord.as_deref().unwrap_or("—"),
                    entry.owner_label, status_label(entry), conflict_text(entry, snapshot));
                let mut row = div().flex().flex_col().gap_1()
                    .child(Label::new(entry.action_label.clone())).child(Label::new(detail));
                if let Some(reason) = reason_text(entry) { row = row.child(Label::new(reason)); }
                if entry_is_editable(entry) && let Some(request) = request {
                    row = row.child(Button::new(SharedString::from(format!("directory-edit-{}", entry.id.as_str())))
                        .label("Edit").on_click(cx.listener(move |view, _, window, cx| {
                            if window.is_window_active() && let Ok(Some(native)) = checked_native_window(window) {
                                view.refresh(Some((request.clone(), window.window_handle().window_id(), native)), cx);
                            }
                        })));
                }
                list = list.child(row);
            }
            body = body.child(list);
        }
        body
    }
}

impl RootWindow {
    pub(super) fn open_hotkey_directory(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced() { return; }
        if let Some((window, view, _)) = self.hotkey_directory.as_ref() {
            let revealed = window.update(cx, |_, window, cx| {
                if let Ok(Some(native)) = checked_native_window(window) {
                    let _ = activate_native_window(native);
                }
                view.update(cx, |view, cx| view.input.focus_handle(cx).focus(window, cx));
            }).is_ok();
            if revealed { return; }
            self.hotkey_directory = None;
        }
        let root = cx.entity().downgrade();
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions { title: Some("Hotkey Directory".into()), ..Default::default() }),
            ..Default::default()
        };
        let (window, view) = match gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| DirectoryView::new(root, window, cx))
        }) {
            Ok(opened) => opened,
            Err(error) => {
                self.restart_status = Some(format!("Could not open Hotkey Directory: {error}"));
                cx.notify();
                return;
            }
        };
        let id = window.window_id();
        let root = cx.entity().downgrade();
        let subscription = cx.on_window_closed(move |cx, closed| {
            if closed == id {
                let _ = root.update(cx, |root, cx| {
                    if root.hotkey_directory.as_ref().is_some_and(|(window, _, _)| window.window_id() == id) {
                        root.hotkey_directory = None;
                        cx.notify();
                    }
                });
            }
        });
        view.update(cx, |view, cx| view.refresh(None, cx));
        self.hotkey_directory = Some((window, view, subscription));
        cx.notify();
    }

    fn directory_reveal_launcher(
        &mut self, request: HotkeyDirectoryEditRequest, settings: Settings,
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
                    let current = publication(&settings, &root.invocation);
                    let valid = root.hotkey_directory.as_ref().is_some_and(|(window, view, _)| {
                        let same_view = view.entity_id() == origin.view;
                        let view = view.read(cx);
                        navigation_current(origin.serial, view.request,
                            same_view, window.window_id() == origin.window)
                            && view.publication.as_ref() == Some(&current)
                            && validate_edit_request(&request, view.snapshot.as_ref())
                                == Ok(EditDestination::MainSettings(MainSetting::Launcher))
                    });
                    if !valid { return; }
                    let native_current = root.hotkey_directory.as_ref().is_some_and(|(source, _, _)|
                        source.update(cx, |_, window, _| window.is_window_active()
                            && checked_native_window(window).ok().flatten() == Some(origin.native)).unwrap_or(false));
                    if !native_current { return; }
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
                    if let Some(view) = root.settings_hotkey.clone() {
                        window.on_next_frame(move |window, cx| {
                            view.update(cx, |view, cx| { view.focus_control(window, cx); });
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
    use super::{navigation_current, parse_hotkey, snapshot, Publication};
    use multi_launcher::hotkey::directory::Status;

    #[test]
    fn replaced_directory_cannot_deliver_an_old_navigation() {
        assert!(navigation_current(4, 4, true, true));
        assert!(!navigation_current(4, 5, true, true));
        assert!(!navigation_current(4, 4, false, true));
        assert!(!navigation_current(4, 4, true, false));
    }

    #[test]
    fn active_requires_matching_runtime_chord_and_generation() {
        let hotkey = parse_hotkey("F2").unwrap();
        let mut publication = Publication {
            chords: [Some("F2".into()), None, None, None],
            launcher: Some((7, hotkey)), help: None, shared: false,
        };
        let current = snapshot(&publication, 2);
        assert_eq!(current.entries().iter().find(|e| e.id.as_str() == "main.launcher").unwrap().status,
            Status::Active { generation: 7 });
        publication.chords[0] = Some("F3".into());
        let changed = snapshot(&publication, 3);
        assert_eq!(changed.entries().iter().find(|e| e.id.as_str() == "main.launcher").unwrap().status,
            Status::Unknown);
        publication.launcher = None;
        assert_eq!(snapshot(&publication, 4).entries().iter().find(|e| e.id.as_str() == "main.launcher").unwrap().status,
            Status::Unknown);
    }
}
