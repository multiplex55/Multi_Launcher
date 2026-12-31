use super::*;
use utility_host::{MacroChildKind, MacroGeometry};
use multi_launcher::mkmacro::{
    MkAction, MkWindowMatcher, SearchRegion, validation::validate_window_matcher, windows::WindowCandidate,
};

mod launcher;
mod screen;
pub(super) use screen::{pointed_identity, selected_candidate};

const TITLE_HEIGHT: f32 = 43.;
const KEY: FloatingWindowKey = FloatingWindowKey::MkMacroWindowPicker;
fn picker_default(kind: MacroChildKind, viewport: Option<AppliedWindowSize>) -> PreferredWindowSize {
    let (width, mut height) = kind.sizes().0;
    // Stock Launcher Picker specifies only width and fills the remaining
    // vertical space with its non-shrinking results scroll area.
    if kind == MacroChildKind::LauncherPicker && let Some(viewport) = viewport {
        height = viewport.height.clamp(MIN_SIZE.height, MAX_SIZE.height);
    }
    PreferredWindowSize { width, height }
}
const MIN_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 320.,
    height: 240.,
};
const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: 2000.,
    height: 1600.,
};
const CRITERIA: [&str; 4] = [
    "Executable",
    "Title contains",
    "Regex (takes precedence over title contains)",
    "Class",
];

enum Phase {
    List,
    ScreenPick(screen::ScreenPick),
    Preview,
}

enum Slot {
    Position(position_picker::PositionSlot),
    Condition(condition::WindowTarget),
    ConditionVisual(condition::VisualTarget),
    Launcher(launcher::Source),
    Window(action_draft::Kind),
    Visual(action_draft::Kind, bool),
}

enum Selection {
    Window(MkWindowMatcher),
    LauncherAction { index: usize, convert: bool },
}

fn window_slot_matches(kind: action_draft::Kind, payload: &action_draft::Payload, count: usize) -> bool {
    payload.window_picker_shape() == Some((kind, count))
}

fn visual_kind(payload: &action_draft::Payload) -> Option<action_draft::Kind> {
    match payload {
        action_draft::Payload::Image { kind, .. } | action_draft::Payload::Ocr { kind, .. } => Some(*kind),
        action_draft::Payload::Screenshot(_) => Some(action_draft::Kind::CaptureScreenshot),
        action_draft::Payload::PixelFind(_) => Some(action_draft::Kind::PixelFind),
        action_draft::Payload::VisualWait(_) => Some(action_draft::Kind::WaitForVisualChange),
        _ => None,
    }
}

fn visual_slot_matches(kind: action_draft::Kind, payload: &action_draft::Payload, client_area: bool, mode: &str) -> bool {
    visual_kind(payload) == Some(kind) && mode == if client_area { "Client Area" } else { "Window" }
}

pub(super) fn has_visual_matcher(payload: &action_draft::Payload, count: usize) -> bool {
    visual_kind(payload).is_some() && count >= 10
}

pub(super) fn visual_title_peer(
    payload: &action_draft::Payload, count: usize, mode: &str, index: usize,
) -> Option<usize> {
    if !has_visual_matcher(payload, count) || !matches!(mode, "Window" | "Client Area") {
        return None;
    }
    match index { 7 => Some(8), 8 => Some(7), _ => None }
}

// Preserve untouched legacy matchers, including empty optional criteria. Once
// either title field is edited, its visible values determine the saved mode.
pub(super) fn prepare_visual_title(
    payload: &action_draft::Payload, count: usize, values: &mut [SharedString], edited: usize,
) -> Option<(Option<String>, Option<String>)> {
    let (mode, _) = visual_matcher_fields(values, count)?;
    let peer = visual_title_peer(payload, count, mode.as_str(), edited)?;
    if !values[edited].is_empty() && !values[peer].is_empty() {
        values[peer] = "".into();
    }
    let optional = |value: &SharedString| (!value.is_empty()).then(|| value.to_string());
    Some((optional(&values[7]), optional(&values[8])))
}

pub(super) fn finish_visual_title(action: &mut MkAction, title: Option<String>, regex: Option<String>) {
    let region = match action {
        MkAction::ImageFind(p) | MkAction::ImageClick(p) => &mut p.region,
        MkAction::OcrFindText(p) => &mut p.search.region,
        MkAction::OcrClickText(p) => &mut p.search.region,
        MkAction::OcrReadText(p) => &mut p.region,
        MkAction::FindPixel(p) => &mut p.region,
        MkAction::CaptureScreenshot(p) => &mut p.region,
        MkAction::WaitForVisualChange(p) => &mut p.region,
        _ => return,
    };
    if let SearchRegion::Window { matcher } | SearchRegion::ClientArea { matcher } = region {
        matcher.title = title;
        matcher.title_regex = regex;
    }
}

// Metadata fields follow the action fields in the same vector. A short or
// replaced draft must never lend its metadata inputs to the matcher picker.
fn visual_matcher_fields<T>(fields: &[T], payload_count: usize) -> Option<(&T, &[T])> {
    let payload = fields.get(..payload_count)?;
    Some((payload.get(4)?, payload.get(6..10)?))
}

impl Slot {
    fn fields<'a>(&self, pane: &'a Pane, app: &App) -> Option<&'a [Entity<InputState>]> {
        match self {
            Self::ConditionVisual(target) => target.window_fields(pane, app),
            Self::Visual(kind, client_area) => {
                let editor = pane.editor.as_ref()?;
                let (mode, fields) = visual_matcher_fields(&editor.fields, editor.payload_field_count)?;
                if mode.read(app).has_active_composition()
                    || !visual_slot_matches(*kind, &editor.payload, *client_area, mode.read(app).value().as_str()) {
                    return None;
                }
                if fields.iter().any(|field| field.read(app).has_active_composition()) { return None; }
                Some(fields)
            }
            Self::Window(kind) => {
                let editor = pane.editor.as_ref()?;
                if !window_slot_matches(*kind, &editor.payload, editor.payload_field_count) {
                    return None;
                }
                let fields = editor.fields.get(..editor.payload_field_count)?;
                if fields.iter().any(|field| field.read(app).has_active_composition()) {
                    return None;
                }
                Some(fields)
            }
            Self::Position(slot) => {
                let editor = pane.editor.as_ref()?;
                if slot.target(&editor.payload) != Some(action_draft::ClickTarget::MatchedWindow) {
                    return None;
                }
                let start = slot.fields_start() + action_draft::CLICK_PROCESS;
                editor.fields.get(start..start + 4)
            }
            Self::Condition(target) => Some(target.fields(pane, app)?.as_slice()),
            Self::Launcher(source) => {
                let editor = pane.editor.as_ref()?;
                match source.purpose {
                    launcher::Purpose::Process => {
                        if editor.payload_field_count != action_draft::PROCESS_FIELD_COUNT
                            || !matches!(
                                editor.payload,
                                action_draft::Payload::Process { .. }
                            )
                        {
                            return None;
                        }
                        let fields = editor
                            .fields
                            .get(..action_draft::PROCESS_FIELD_COUNT)?;
                        if fields
                            .iter()
                            .any(|field| field.read(app).has_active_composition())
                        {
                            return None;
                        }
                        Some(fields)
                    }
                    launcher::Purpose::LauncherCommand => {
                        if editor.payload_field_count != 1
                            || !matches!(
                                editor.payload,
                                action_draft::Payload::LauncherCommand(_)
                            )
                            || editor.fields.first()?.read(app).has_active_composition()
                        {
                            return None;
                        }
                        editor.fields.get(..1)
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod window_slot_tests {
    use super::{
        action_draft::{Kind, Payload}, finish_visual_title, has_visual_matcher,
        prepare_visual_title, visual_slot_matches, visual_title_peer, window_slot_matches,
        MkAction, MkWindowMatcher, SearchRegion, SharedString,
    };

    #[::core::prelude::v1::test]
    fn visual_title_peer_covers_only_window_regions_of_visual_actions() {
        for kind in [Kind::CaptureScreenshot, Kind::WaitForVisualChange, Kind::ImageFind,
            Kind::ImageClick, Kind::OcrFind, Kind::OcrClick, Kind::OcrRead, Kind::PixelFind]
        {
            let payload = Payload::from_action(kind.default_action()).unwrap();
            let count = payload.values().len();
            assert!(has_visual_matcher(&payload, count));
            for mode in ["Window", "Client Area"] {
                assert_eq!(visual_title_peer(&payload, count, mode, 7), Some(8));
                assert_eq!(visual_title_peer(&payload, count, mode, 8), Some(7));
                assert_eq!(visual_title_peer(&payload, count, mode, 6), None);
                assert_eq!(visual_title_peer(&payload, 9, mode, 7), None);
            }
            assert_eq!(visual_title_peer(&payload, count, "Desktop", 7), None);
        }
        let pixel = Payload::from_action(Kind::PixelCheck.default_action()).unwrap();
        assert!(!has_visual_matcher(&pixel, pixel.values().len()));
    }

    #[::core::prelude::v1::test]
    fn visual_title_edits_select_the_last_mode_and_preserve_untouched_legacy_values() {
        let mut original = Kind::CaptureScreenshot.default_action();
        let MkAction::CaptureScreenshot(screenshot) = &mut original else { unreachable!() };
        screenshot.region = SearchRegion::Window { matcher: MkWindowMatcher {
            title: Some("Original".into()), title_regex: Some(String::new()),
            process: Some("fixture.exe".into()), class: None,
        }};
        let draft = Payload::from_action(original.clone()).unwrap();
        let fields = draft.values();
        assert_eq!(draft.compose(fields.iter().map(String::as_str).collect::<Vec<_>>()), Ok(original));

        for (last, title, regex, expected_title, expected_regex) in [
            (8, "Edited", "^New$", None, Some("^New$")),
            (7, "Original", "^New$", Some("Original"), None),
        ] {
            let mut values: Vec<SharedString> = fields.iter().cloned().map(Into::into).collect();
            values[7] = title.into();
            values[8] = regex.into();
            let (title, regex) = prepare_visual_title(&draft, fields.len(), &mut values, last).unwrap();
            let mut result = draft.compose(values.iter().map(|v| v.as_str()).collect::<Vec<_>>()).unwrap();
            finish_visual_title(&mut result, title, regex);
            let MkAction::CaptureScreenshot(screenshot) = result else { panic!("Expected screenshot") };
            let SearchRegion::Window { matcher } = screenshot.region else { panic!("Expected window") };
            assert_eq!(matcher.title.as_deref(), expected_title);
            assert_eq!(matcher.title_regex.as_deref(), expected_regex);
            assert_eq!(matcher.process.as_deref(), Some("fixture.exe"));
        }
    }

    #[::core::prelude::v1::test]
    fn visual_picker_rejects_short_or_replaced_payload_before_reading_mode() {
        let fields = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];
        for count in 0..10 {
            assert!(super::visual_matcher_fields(&fields[..count], count).is_none());
            assert!(super::visual_matcher_fields(&fields, count).is_none());
        }
        assert!(super::visual_matcher_fields(&fields, 13).is_none());
        let (mode, matcher) = super::visual_matcher_fields(&fields, 10).unwrap();
        assert_eq!(*mode, 4);
        assert_eq!(matcher, &[6, 7, 8, 9]);
    }

    #[::core::prelude::v1::test]
    fn visual_picker_rejects_changed_region_or_action() {
        let draft = Payload::from_action(Kind::CaptureScreenshot.default_action()).unwrap();
        assert!(visual_slot_matches(Kind::CaptureScreenshot, &draft, false, "Window"));
        assert!(!visual_slot_matches(Kind::CaptureScreenshot, &draft, false, "Client Area"));
        assert!(!visual_slot_matches(Kind::CaptureScreenshot, &draft, false, "Rectangle"));
        assert!(!visual_slot_matches(Kind::WaitForVisualChange, &draft, false, "Window"));
        let ocr = Payload::from_action(Kind::OcrFind.default_action()).unwrap();
        assert!(visual_slot_matches(Kind::OcrFind, &ocr, true, "Client Area"));
        assert!(!visual_slot_matches(Kind::OcrClick, &ocr, true, "Client Area"));
        assert!(!visual_slot_matches(Kind::OcrFind, &ocr, true, "Window"));
    }

    #[::core::prelude::v1::test]
    fn mkmacro_launcher_picker_attached_width_uses_available_height_without_changing_native_defaults() {
        use super::{AppliedWindowSize, MacroChildKind, picker_default};
        let viewport = Some(AppliedWindowSize { width: 1516., height: 870. });
        let launcher = picker_default(MacroChildKind::LauncherPicker, viewport);
        let window = picker_default(MacroChildKind::WindowPicker, viewport);
        assert_eq!((launcher.width, launcher.height), (680., 870.));
        assert_eq!((window.width, window.height), (720., 600.));
        assert_eq!(MacroChildKind::LauncherPicker.sizes().0, (680., 600.));
    }

    #[::core::prelude::v1::test]
    fn picker_rejects_retired_and_rehosted_native_mounts() {
        use super::{picker_mount_current, utility_mount::MountOwner};
        let owner = MountOwner::default();
        let original = owner.attach();
        assert!(picker_mount_current(&original, &original));
        let rehosted = owner.attach();
        assert!(!picker_mount_current(&original, &original));
        assert!(!picker_mount_current(&rehosted, &original));
        assert!(picker_mount_current(&rehosted, &rehosted));
        assert!(!picker_mount_current(&rehosted, &MountOwner::default().attach()));
        owner.retire();
        assert!(!picker_mount_current(&rehosted, &rehosted));
    }

    #[::core::prelude::v1::test]
    fn move_state_picker_rejects_changed_kind_and_field_shape() {
        use multi_launcher::mkmacro::MkWindowState;
        let movement = Payload::from_action(Kind::WindowMoveResize.default_action()).unwrap();
        assert!(window_slot_matches(Kind::WindowMoveResize, &movement, 8));
        assert!(!window_slot_matches(Kind::WindowMoveResize, &movement, 4));
        assert!(!window_slot_matches(Kind::WindowMinimize, &movement, 8));

        let mut state = Payload::from_action(Kind::WindowMinimize.default_action()).unwrap();
        assert!(window_slot_matches(Kind::WindowMinimize, &state, 4));
        assert!(state.select_window_state(MkWindowState::Maximize));
        assert!(!window_slot_matches(Kind::WindowMinimize, &state, 4));
        assert!(window_slot_matches(Kind::WindowMaximize, &state, 4));
    }

    #[test]
    fn window_picker_rejects_changed_action_or_field_shape() {
        let activate = Payload::from_action(Kind::WindowActivate.default_action()).unwrap();
        let close = Payload::from_action(Kind::WindowClose.default_action()).unwrap();
        assert!(window_slot_matches(Kind::WindowActivate, &activate, 6));
        assert!(!window_slot_matches(Kind::WindowWait, &activate, 6));
        assert!(!window_slot_matches(Kind::WindowActivate, &activate, 4));
        assert!(window_slot_matches(Kind::WindowClose, &close, 4));
        assert!(!window_slot_matches(Kind::WindowClose, &activate, 4));
    }
}

struct Destination {
    pane: WeakEntity<Pane>,
    pane_id: EntityId,
    host: AnyWindowHandle,
    mount: utility_mount::MountReceipt,
    receipt: Receipt,
    editor_draft: EditorDraftReceipt,
    visual_generation: Option<Rc<()>>,
    slot: Slot,
    fields: Vec<Entity<InputState>>,
}

fn picker_mount_current(current: &utility_mount::MountReceipt, expected: &utility_mount::MountReceipt) -> bool {
    current.is_current() && current.matches(expected)
}

impl Destination {
    fn current(&self, picker: EntityId, pane: &Pane, app: &App) -> bool {
        picker_mount_current(&pane.mount, &self.mount)
            && pane.host.window_id() == self.host.window_id()
            && pane.receipt == self.receipt
            && self.visual_generation.as_ref()
                .is_none_or(|generation| Rc::ptr_eq(generation, &pane.visual_monitor_generation))
            && pane.picker_parent_interactive(app)
            && pane.manager.upgrade().is_some_and(|manager| {
                manager
                    .read(app)
                    .action_editor
                    .as_ref()
                    .is_some_and(|pane| pane.entity_id() == self.pane_id)
            })
            && pane.native_host.is_some_and(native_window_is_valid)
            && pane
                .window_picker
                .as_ref()
                .is_some_and(|view| view.entity_id() == picker)
            && pane.editor.as_ref().is_some_and(|editor| {
                self.slot
                    .fields(pane, app)
                    .is_some_and(|fields| self.editor_draft.matches(editor, fields, app))
            })
    }
}

pub(super) struct Picker {
    destination: Destination,
    host: AnyWindowHandle,
    attached_host: AnyWindowHandle,
    root: WeakEntity<RootWindow>,
    popout: bool,
    transition: bool,
    focus: FocusHandle,
    title_focus: FocusHandle,
    resize_focus: FocusHandle,
    window_owner: utility_mount::MountOwner,
    window_mount: utility_mount::MountReceipt,
    geometry: Option<MacroGeometry>,
    collapsed: bool,
    focus_pending: bool,
    focus_index: Option<usize>,
    input: [Entity<InputState>; 5],
    input_observers: Vec<Subscription>,
    parent_observers: Vec<Subscription>,
    criteria: [bool; 4],
    phase: Phase,
    process_path: String,
    rows: Vec<WindowCandidate>,
    selected: Option<usize>,
    conversion_confirmation: Option<usize>,
    epoch: u64,
    loading: bool,
    error: Option<String>,
    scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
}

impl Pane {
    pub(super) fn visual_window_picker_trigger(&self, kind: action_draft::Kind, client_area: bool, enabled: bool, cx: &mut Context<Self>) -> Button {
        Button::new("mkmacro-visual-choose-window").label("Choose Window…").disabled(!enabled)
            .on_click(cx.listener(move |pane, _, window, cx| pane.open_window_picker(Slot::Visual(kind, client_area), window, cx)))
    }
    pub(super) fn window_action_fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(Editor { payload, fields, payload_field_count, .. }) = &self.editor else {
            return Empty.into_any_element();
        };
        let Some((kind, count)) = payload.window_picker_shape() else { return Empty.into_any_element(); };
        let Some(fields) = fields.get(..count).filter(|_| *payload_field_count == count) else {
            return Label::new("Window fields are unavailable. Reopen the action.").into_any_element();
        };
        let enabled = self.interactive(cx);
        let mut form = div().id("mkmacro-window-action").flex().flex_col().gap_2()
            .child(Label::new("Window").id("mkmacro-window-action-title"))
            .children([(0, "Executable"), (1, "Title contains"), (2, "Title regex"), (3, "Class")]
                .into_iter().map(|(index, label)| Self::click_input(fields, index, label, 165., enabled)))
            .child(Button::new("mkmacro-window-action-choose")
                .label("Choose Window…")
                .accessibility_label("Choose Window")
                .disabled(!enabled)
                .on_click(cx.listener(move |pane, _, window, cx| {
                    pane.open_window_picker(Slot::Window(kind), window, cx);
                })));
        if !fields[1].read(cx).value().is_empty() && !fields[2].read(cx).value().is_empty() {
            form = form.child(Label::new("Title regex takes precedence over Title contains.")
                .id("mkmacro-window-action-regex-help").text_sm());
        }
        if matches!(payload, action_draft::Payload::Window { wait: Some(_), .. }) {
            form = form.child(self.window_number(4, "Timeout (ms)", 165., enabled, cx))
                .child(Label::new("0 = wait forever").id("mkmacro-window-action-timeout-help").text_sm())
                .child(self.window_number(5, "Poll (ms)", 165., enabled, cx));
        }
        if matches!(payload, action_draft::Payload::WindowMoveResize(_)) {
            form = form.child(self.window_move_pair_fields(true, enabled, cx))
                .child(self.window_move_pair_fields(false, enabled, cx));
        }
        if let Some(state) = payload.window_state() {
            let Some(editor) = &self.editor else { return Empty.into_any_element(); };
            let draft = editor.comment.entity_id();
            let receipt = self.receipt;
            let mount = self.mount.clone();
            let owner = cx.weak_entity();
            form = form.child(Label::new("Window state").id("mkmacro-window-state-label"))
                .child(div().flex().gap_1().children([
                    ("mkmacro-window-minimize", "Minimize", multi_launcher::mkmacro::MkWindowState::Minimize),
                    ("mkmacro-window-maximize", "Maximize", multi_launcher::mkmacro::MkWindowState::Maximize),
                    ("mkmacro-window-restore", "Restore", multi_launcher::mkmacro::MkWindowState::Restore),
                ].into_iter().map(|(id, label, choice)| {
                    let owner = owner.clone();
                    let mount = mount.clone();
                    Button::new(id).label(label).selected(state == choice).disabled(!enabled)
                        .on_click(move |_, window, app| {
                            let _ = owner.update(app, |pane, cx| {
                                if pane.receipt != receipt || !mount.matches(&pane.mount)
                                    || !pane.in_host(window) || !pane.interactive(cx) { return; }
                                let Some(editor) = pane.editor.as_mut() else { return; };
                                if editor.comment.entity_id() != draft { return; }
                                if editor.payload.window_state() == Some(state)
                                    && editor.payload.select_window_state(choice) {
                                    editor.error = None;
                                    cx.notify();
                                }
                            });
                        })
                })));
        }
        form.into_any_element()
    }

    fn window_move_pair_fields(&self, moving: bool, enabled: bool, cx: &mut Context<Self>) -> AnyElement {
        let Some(editor) = &self.editor else { return Empty.into_any_element(); };
        let Some(fields) = editor.fields.get(..8).filter(|_| editor.payload_field_count == 8) else {
            return Empty.into_any_element();
        };
        let start = if moving { 4 } else { 6 };
        let active = !fields[start].read(cx).value().is_empty() || !fields[start + 1].read(cx).value().is_empty();
        let receipt = self.receipt;
        let mount = self.mount.clone();
        let draft = editor.comment.entity_id();
        let owner = cx.weak_entity();
        let button = Button::new(if moving { "mkmacro-window-move-toggle" } else { "mkmacro-window-resize-toggle" })
            .label(if moving { "Move" } else { "Resize" }).selected(active).disabled(!enabled)
            .on_click(move |_, window, app| {
                let _ = owner.update(app, |pane, cx| {
                    if pane.receipt != receipt || !mount.matches(&pane.mount)
                        || !pane.in_host(window) || !pane.interactive(cx) { return; }
                    let Some(editor) = pane.editor.as_mut() else { return; };
                    if editor.comment.entity_id() != draft
                        || !matches!(editor.payload, action_draft::Payload::WindowMoveResize(_)) { return; }
                    let Some(pair) = editor.fields.get(start..start + 2)
                        .filter(|_| editor.payload_field_count == 8) else { return };
                    if pair.iter().any(|field| field.read(cx).has_active_composition()) { return; }
                    let active = pair.iter().any(|field| !field.read(cx).value().is_empty());
                    let values = if active { ["", ""] } else if moving { ["0", "0"] } else { ["1200", "800"] };
                    pane.mouse_numeric_epoch = Rc::new(());
                    pane.numeric_drag = None;
                    for (field, value) in pair.iter().zip(values) {
                        field.update(cx, |input, cx| input.set_value(value, window, cx));
                    }
                    editor.error = None;
                    cx.notify();
                });
            });
        let mut form = div().flex().flex_col().gap_1().child(button);
        if active {
            let labels = if moving { ["X", "Y"] } else { ["Width", "Height"] };
            form = form.child(self.window_number(start, labels[0], 120., enabled, cx))
                .child(self.window_number(start + 1, labels[1], 120., enabled, cx));
        }
        form.into_any_element()
    }

    pub(super) fn window_picker_trigger(
        &self,
        slot: position_picker::PositionSlot,
        enabled: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        Button::new("mkmacro-choose-window")
            .label("Choose Window…")
            .accessibility_label("Choose Window")
            .disabled(!enabled)
            .on_click(
                cx.listener(move |pane, _, window, cx| {
                    pane.open_window_picker(Slot::Position(slot), window, cx)
                }),
            )
    }

    pub(super) fn open_condition_window_picker(
        &mut self,
        target: condition::WindowTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_window_picker(Slot::Condition(target), window, cx);
    }

    pub(super) fn open_condition_visual_window_picker(
        &mut self, target: condition::VisualTarget, window: &mut Window, cx: &mut Context<Self>,
    ) {
        self.open_window_picker(Slot::ConditionVisual(target), window, cx);
    }

    fn open_window_picker(
        &mut self,
        slot: Slot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.interactive(cx)
            || !self.in_host(window)
            || self.position_picker.is_some()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || !self.native_host.is_some_and(|native| {
                native_window_is_valid(native)
                    && current_foreground_identity() == Some(native.identity)
            })
        {
            return;
        }
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        let Some(fields) = slot.fields(self, cx) else {
            return;
        };
        let editor_draft = EditorDraftReceipt::capture(editor, fields, cx);
        let visual_generation = matches!(&slot, Slot::Visual(..))
            .then(|| self.visual_monitor_generation.clone());
        let destination = Destination {
            pane: cx.weak_entity(),
            pane_id: cx.entity_id(),
            host: self.host,
            mount: self.mount.clone(),
            receipt: self.receipt,
            editor_draft,
            visual_generation,
            slot,
            fields: fields.to_vec(),
        };
        let initial_host = self.host;
        let root = self.root.clone();
        let Some(attached_host) = root.upgrade().and_then(|root| root.read(cx).root_window) else {
            return;
        };
        let native_parent = self.popout;
        let window_owner = utility_mount::MountOwner::default();
        let picker = cx.new(|cx| Picker {
            destination,
            host: initial_host,
            attached_host,
            root: root.clone(),
            popout: false,
            transition: false,
            focus: cx.focus_handle(),
            title_focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            window_mount: window_owner.attach(),
            geometry: None,
            window_owner,
            collapsed: false,
            focus_pending: true,
            focus_index: None,
            input: Picker::inputs(Default::default(), window, cx),
            input_observers: Vec::new(),
            parent_observers: Vec::new(),
            criteria: [true, true, false, false],
            phase: Phase::List,
            process_path: String::new(),
            rows: Vec::new(),
            selected: None,
            conversion_confirmation: None,
            epoch: 0,
            loading: false,
            error: None,
            scroll: ScrollHandle::new(),
            preview_scroll: ScrollHandle::new(),
        });
        self.window_picker = Some(picker.clone());
        let parent_entity = cx.entity();
        picker.update(cx, |view, cx| {
            view.observe_parent(&parent_entity, &self.manager, cx);
            view.observe_inputs(cx);
            if !matches!(view.destination.slot, Slot::Launcher(_)) {
                view.refresh(cx);
            }
        });
        window.defer(cx, move |window, app| {
            if native_parent {
                picker.update(app, |view, cx| view.rehost(window, cx));
            }
            let _ = root.update(app, |_, cx| cx.notify());
        });
        cx.notify();
    }
}

impl Picker {
    fn geometry_kind(&self) -> MacroChildKind {
        match self.destination.slot {
            Slot::Launcher(_) => MacroChildKind::LauncherPicker,
            _ => MacroChildKind::WindowPicker,
        }
    }

    fn title(&self) -> &'static str {
        match self.destination.slot {
            Slot::Launcher(_) => "Choose Launcher Action",
            _ => "Window Picker",
        }
    }

    fn inputs(
        values: [SharedString; 5],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> [Entity<InputState>; 5] {
        values.map(|value| cx.new(|cx| InputState::new(window, cx).default_value(value)))
    }

    fn observe_parent(
        &mut self,
        parent: &Entity<Pane>,
        manager: &WeakEntity<Manager>,
        cx: &mut Context<Self>,
    ) {
        self.parent_observers = vec![
            cx.observe_release(parent, |view, _, cx| view.retire_host(cx)),
            cx.observe(parent, |view, _, cx| {
                if !view.parent_current(cx.entity_id(), cx) {
                    view.retire_host(cx);
                }
            }),
        ];
        if matches!(self.destination.slot, Slot::Condition(_) | Slot::ConditionVisual(_) | Slot::Launcher(_) | Slot::Window(_) | Slot::Visual(..))
            && let Some(manager) = manager.upgrade()
        {
            self.parent_observers.push(cx.observe(&manager, |view, _, cx| {
                if !view.parent_current(cx.entity_id(), cx) {
                    view.retire_host(cx);
                }
            }));
        }
    }

    fn retire_host(&mut self, cx: &mut Context<Self>) {
        if self.transition {
            return;
        }
        self.transition = true;
        MacroGeometry::retire(&mut self.geometry, self.root.clone(), cx);
        let host = self.host;
        let popout = self.popout;
        let root = self.root.clone();
        let parent = self.destination.pane.clone();
        let id = cx.entity_id();
        cx.defer(move |app| {
            let _ = parent.update(app, |pane, cx| {
                if pane
                    .window_picker
                    .as_ref()
                    .is_some_and(|picker| picker.entity_id() == id)
                {
                    pane.window_picker = None;
                    cx.notify();
                }
            });
            if popout {
                let _ = host.update(app, |_, window, _| window.remove_window());
            }
            let _ = root.update(app, |_, cx| cx.notify());
        });
    }

    fn observe_inputs(&mut self, cx: &mut Context<Self>) {
        self.input_observers = self
            .input
            .iter()
            .map(|input| {
                cx.subscribe(input, |view: &mut Self, source, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        if source.entity_id() == view.input[0].entity_id()
                            && let Slot::Launcher(source_slot) = &view.destination.slot
                        {
                            view.conversion_confirmation = None;
                            if source_slot.purpose == launcher::Purpose::Process {
                                view.error = None;
                            }
                        }
                        cx.notify();
                    }
                })
            })
            .collect();
    }

    fn parent_current(&self, id: EntityId, app: &App) -> bool {
        self.destination
            .pane
            .upgrade()
            .is_some_and(|pane| self.destination.current(id, pane.read(app), app))
    }

    fn current(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !self.transition
            && self.host.window_id() == window.window_handle().window_id()
            && self.parent_current(cx.entity_id(), cx)
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && checked_native_window(window)
                .ok()
                .flatten()
                .is_some_and(|native| {
                    native_window_is_valid(native)
                        && current_foreground_identity() == Some(native.identity)
                })
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.epoch = self.epoch.wrapping_add(1);
        let epoch = self.epoch;
        self.selected = None;
        self.rows.clear();
        self.loading = true;
        self.error = None;
        cx.spawn(async move |view, cx| {
            let result = cx
                .background_executor()
                .spawn(async {
                    multi_launcher::multi_manager::win::enumerate_top_level_windows()
                        .map(|windows| windows.into_iter().map(WindowCandidate::from).collect())
                        .map_err(|error| error.to_string())
                })
                .await;
            let _ = view.update(cx, |picker, cx| {
                if picker.epoch != epoch || !picker.parent_current(cx.entity_id(), cx) {
                    return;
                }
                picker.loading = false;
                match result {
                    Ok(rows) => picker.rows = rows,
                    Err(error) => picker.error = Some(error),
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn offered(&self, index: usize, query: &str) -> Option<&WindowCandidate> {
        let row = self.rows.get(index)?;
        visible(row, query).then_some(row)
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.input[0].read(cx).value().to_lowercase();
        let Some(row) = self
            .selected
            .and_then(|index| self.offered(index, &query))
            .cloned()
        else {
            return;
        };
        self.preview_candidate(row, window, cx);
    }

    fn preview_candidate(
        &mut self,
        row: WindowCandidate,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let exe = row.executable.trim();
        let executable = exe
            .rsplit(['/', '\\'])
            .next()
            .filter(|name| !name.is_empty())
            .or_else(|| {
                row.process_path
                    .trim()
                    .rsplit(['/', '\\'])
                    .next()
                    .filter(|name| !name.is_empty())
            })
            .unwrap_or_default()
            .to_owned();
        self.process_path = row.process_path;
        let values = [executable, row.title, String::new(), row.class_name];
        for (field, value) in self.input[1..].iter().zip(values) {
            field.update(cx, |input, cx| input.set_value(value, window, cx));
        }
        self.criteria = [true, true, false, false];
        self.phase = Phase::Preview;
        self.preview_scroll = ScrollHandle::new();
        self.focus_index = None;
        self.error = None;
        if window.is_window_active() {
            self.focus.focus(window, cx);
        } else {
            self.focus_pending = true;
        }
        cx.notify();
    }

    fn matcher(&self, app: &App) -> Result<MkWindowMatcher, String> {
        let values = std::array::from_fn(|index| self.input[index + 1].read(app).value());
        compose(self.criteria, &values)
    }

    fn finish(
        &mut self,
        selection: Option<Selection>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.transition || self.host.window_id() != window.window_handle().window_id() {
            return false;
        }
        let id = cx.entity_id();
        let picker = cx.weak_entity();
        let parent = self.destination.pane.clone();
        let parent_host = self.destination.host;
        let picker_host = self.host;
        let popout = self.popout;
        let restore_parent_activation = window.is_window_active();
        let root = self.root.clone();
        self.transition = true;
        window.defer(cx, move |window, app| {
            if window.window_handle().window_id() != picker_host.window_id()
                || !picker.upgrade().is_some_and(|picker| {
                    let state = picker.read(app);
                    state.transition
                        && state.popout == popout
                        && state.host.window_id() == picker_host.window_id()
                })
            {
                return;
            }
            let _ = picker.update(app, |view, cx| MacroGeometry::retire(&mut view.geometry, view.root.clone(), cx));
            let apply = |window: &mut Window, app: &mut App| {
                parent.update(app, |pane, cx| {
                    let Some(view) = pane
                        .window_picker
                        .clone()
                        .filter(|view| view.entity_id() == id)
                    else {
                        return false;
                    };
                    let current = view.read(cx).destination.current(id, pane, cx);
                    let fields = view.read(cx).destination.fields.clone();
                    let mut return_field = fields.first().cloned();
                    pane.window_picker = None;
                    let launcher_destination = {
                        let state = view.read(cx);
                        match &state.destination.slot {
                            Slot::Launcher(source) => Some((
                                source.clone(),
                                state.destination.editor_draft.clone(),
                            )),
                            _ => None,
                        }
                    };
                    if let (
                        Some(Selection::LauncherAction { index, convert }),
                        Some((source, editor_draft)),
                    ) = (&selection, launcher_destination)
                    {
                        // The editor receipt and its exact fields are rechecked at
                        // delivery, in addition to this parent/window admission.
                        let delivered = if current {
                            pane.editor.as_mut().map(|editor| {
                                editor.deliver_launcher_action(
                                    &editor_draft,
                                    &source,
                                    *index,
                                    *convert,
                                    window,
                                    cx,
                                )
                            })
                        } else {
                            None
                        };
                        match delivered {
                            Some(Ok(launcher::Delivery::Process(_)
                            | launcher::Delivery::LauncherQuery(_))) => {}
                            Some(Ok(launcher::Delivery::Convert(query))) => {
                                if pane.convert_process_draft_to_launcher_query(
                                    query,
                                    window,
                                    cx,
                                ) {
                                    return_field = pane
                                        .editor
                                        .as_ref()
                                        .and_then(|editor| editor.fields.first().cloned());
                                } else if let Some(editor) = pane.editor.as_mut() {
                                    editor.error = Some(
                                        "The Run Program draft changed. Reopen Choose Launcher Action."
                                            .into(),
                                    );
                                }
                            }
                            Some(Err(error)) if current => {
                                if let Some(editor) = pane.editor.as_mut() {
                                    editor.error = Some(error.message(source.purpose).into());
                                }
                            }
                            _ => {}
                        }
                    }
                    if current {
                        if let Some(Selection::Window(matcher)) = selection
                            && !matches!(view.read(cx).destination.slot, Slot::Launcher(_))
                        {
                            if let Some(editor) = pane.editor.as_mut() {
                                match &view.read(cx).destination.slot {
                                    Slot::Condition(target) => target.replace_criteria(editor),
                                    Slot::ConditionVisual(target) => {
                                        target.record_title_edit(editor, matcher.title_regex.is_some());
                                    }
                                    Slot::Visual(..) => {
                                        // Picker replacement uses set_value, which does not emit Change.
                                        editor.visual_title_edit = Some(if matcher.title_regex.is_some() { 8 } else { 7 });
                                    }
                                    _ => {}
                                }
                            }
                            for (field, value) in fields.into_iter().zip([
                                matcher.process,
                                matcher.title,
                                matcher.title_regex,
                                matcher.class,
                            ]) {
                                field.update(cx, |input, cx| {
                                    input.set_value(value.unwrap_or_default(), window, cx)
                                });
                            }
                        }
                        if let Some(return_field) = return_field {
                            return_field.focus_handle(cx).focus(window, cx);
                        }
                    }
                    cx.notify();
                    current
                })
            };
            let returned = if parent_host.window_id() == picker_host.window_id() {
                Ok(apply(window, app))
            } else {
                parent_host.update(app, |_, window, app| apply(window, app))
            };
            let _ = root.update(app, |_, cx| cx.notify());
            if popout {
                window.remove_window();
                if restore_parent_activation && matches!(returned, Ok(Ok(true))) {
                    let _ = parent_host.update(app, |_, window, _| window.activate_window());
                }
            }
        });
        true
    }

    fn transfer_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let values = std::array::from_fn(|index| self.input[index].read(cx).value());
        let targets = Self::inputs(values, window, cx);
        let mut receipts = Vec::with_capacity(targets.len());
        for (source, target) in self.input.iter().zip(&targets) {
            let receipt = source
                .read(cx)
                .preflight_transfer_to(target.read(cx))
                .map_err(|_| {
                    format!("Could not prepare the {} input for transfer.", self.title())
                })?;
            receipts.push(receipt);
        }
        let checked = self
            .input
            .iter()
            .zip(&targets)
            .zip(receipts)
            .map(|((source, target), receipt)| {
                source
                    .read(cx)
                    .validate_transfer_to(target.read(cx), receipt)
                    .map_err(|_| format!("The {} input changed during transfer.", self.title()))
            })
            .collect::<Result<Vec<_>, _>>()?;
        for ((source, target), receipt) in self.input.iter().zip(&targets).zip(checked) {
            source
                .update(cx, |source, cx| {
                    target.update(cx, |target, cx| {
                        target.apply_prevalidated_transfer_from(source, receipt, cx)
                    })
                })
                .map_err(|_| format!("Could not transfer the {} input.", self.title()))?;
        }
        MacroGeometry::retire(&mut self.geometry, self.root.clone(), cx);
        self.input = targets;
        self.observe_inputs(cx);
        self.host = window.window_handle();
        self.window_mount = self.window_owner.attach();
        if matches!(self.phase, Phase::ScreenPick(_)) {
            self.phase = Phase::List;
            self.error = None;
        }
        self.focus_pending = true;
        self.transition = false;
        cx.notify();
        Ok(())
    }

    fn rehost(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(window, cx) {
            return;
        }
        let picker = cx.entity();
        let id = cx.entity_id();
        let old = self.host;
        let attached_host = self.attached_host;
        let root = self.root.clone();
        let popout = self.popout;
        let caption = self.title();
        self.transition = true;
        window.defer(cx, move |_, app| {
            if !picker.read(app).parent_current(id, app) {
                picker.update(app, |picker, cx| {
                    picker.transition = false;
                    picker.retire_host(cx);
                });
                return;
            }
            if popout {
                let mounted = attached_host.update(app, |_, window, app| {
                    picker.update(app, |picker, cx| {
                        picker.transfer_inputs(window, cx)?;
                        picker.popout = false;
                        window.activate_window();
                        Ok::<(), String>(())
                    })
                });
                let mounted = matches!(mounted, Ok(Ok(())));
                if mounted {
                    let _ = old.update(app, |_, window, _| window.remove_window());
                } else {
                    picker.update(app, |picker, cx| {
                        picker.transition = false;
                        picker.error = Some(format!("Could not dock the {caption}."));
                        cx.notify();
                    });
                }
            } else {
                let kind = picker.read(app).geometry_kind();
                let (width, height) = kind.sizes().0;
                let options = WindowOptions {
                    window_bounds: Some(WindowBounds::centered(size(px(width), px(height)), app)),
                    window_min_size: Some(size(px(320.), px(240.))),
                    titlebar: Some(TitlebarOptions {
                        title: Some(format!("{caption} — 1").into()),
                        ..Default::default()
                    }),
                    ..Default::default()
                };
                let body = picker.clone();
                let result = crate::gpui_frontend::open_ordinary_window(options, app, move |window, app| {
                    let close = body.downgrade();
                    window.on_window_should_close(app, move |window, app| {
                        close
                            .update(app, |picker, cx| {
                                if picker.host.window_id() != window.window_handle().window_id() {
                                    return true;
                                }
                                picker.finish(None, window, cx);
                                false
                            })
                            .unwrap_or(true)
                    });
                    body.update(app, |picker, cx| {
                        let result = (|| -> Result<(), String> {
                            let native = checked_native_window(window)?.ok_or("Missing Macro picker window.")?;
                            let root = picker.root.upgrade().ok_or("The launcher has closed.")?;
                            if !picker.parent_current(cx.entity_id(), cx) || picker.geometry_kind() != kind {
                                return Err("The Macro picker owner changed.".into());
                            }
                            picker.transfer_inputs(window, cx)?;
                            picker.popout = true;
                            match MacroGeometry::attach(root.read(cx), kind, native, picker.window_mount.clone(), picker.destination.mount.clone()) {
                                Ok(geometry) => picker.geometry = Some(geometry),
                                Err(error) => tracing::warn!(%error, "could not observe Macro picker geometry"),
                            }
                            Ok(())
                        })();
                        if let Err(error) = result { picker.error = Some(error); }
                    });
                    body
                });
                let failure = match result {
                    Ok((host, _)) if picker.read(app).host.window_id() != host.window_id() => {
                        let _ = host.update(app, |_, window, _| window.remove_window());
                        Some(
                            picker
                                .read(app)
                                .error
                                .clone()
                                .unwrap_or_else(|| format!("Could not move the {caption}")),
                        )
                    }
                    Err(error) => Some(format!("Could not open the {caption}: {error}")),
                    Ok(_) => None,
                };
                if let Some(message) = failure {
                    picker.update(app, |picker, cx| {
                        picker.transition = false;
                        if picker.host.window_id() != picker.attached_host.window_id() {
                            let parent = picker.destination.pane.clone();
                            let failure = message.clone();
                            cx.defer(move |app| {
                                let _ = parent.update(app, |pane, cx| {
                                    *pane.host_error.borrow_mut() = Some(failure);
                                    cx.notify();
                                });
                            });
                            picker.retire_host(cx);
                        } else {
                            picker.error = Some(message);
                            cx.notify();
                        }
                    });
                }
            }
            let _ = root.update(app, |_, cx| cx.notify());
        });
    }

    fn button(
        &self,
        id: &'static str,
        label: &'static str,
        enabled: bool,
        cx: &mut Context<Self>,
        action: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Button {
        Button::new(id)
            .accessibility_label(label)
            .child(div().text_size(px(13.)).child(label))
            .small()
            .h(px(28.))
            .disabled(!enabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.current(window, cx) {
                    action(view, window, cx);
                }
            }))
    }

    fn candidate_columns(values: [&str; 3]) -> gpui::Div {
        div()
            .flex()
            .w_full()
            .min_w(px(0.))
            .gap_2()
            .children(values.into_iter().enumerate().map(|(index, value)| {
                let label = Label::new(value.to_owned())
                    .id(("mkmacro-picker-column-label", index as u64))
                    .w_full()
                    .min_w(px(0.))
                    .truncate();
                div()
                    .id(("mkmacro-picker-column", index as u64))
                    .flex_1()
                    .min_w(px(0.))
                    .child(label)
            }))
    }

    fn footer(&self, cx: &App) -> gpui::Div {
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_1()
            .pt_1()
            .border_t_1()
            .border_color(cx.theme().border)
    }

    fn list(&self, cx: &mut Context<Self>) -> AnyElement {
        let query = self.input[0].read(cx).value().to_lowercase();
        let epoch = self.epoch;
        let mut rows = div()
            .id("mkmacro-window-candidates")
            .flex_1()
            .min_h(px(0.))
            .flex()
            .flex_col()
            .gap_1()
            .overflow_y_scroll()
            .track_scroll(&self.scroll);
        for (index, row) in self
            .rows
            .iter()
            .enumerate()
            .filter(|(_, row)| visible(row, &query))
        {
            let cells = Self::candidate_columns([&row.executable, &row.title, &row.class_name]);
            rows = rows.child(
                Button::new(("mkmacro-window-candidate", index as u64))
                    .accessibility_label(format!(
                        "{}, {}, {}",
                        row.executable, row.title, row.class_name
                    ))
                    .ghost()
                    .small()
                    .w_full()
                    .justify_start()
                    .px_1()
                    .child(cells)
                    .selected(self.selected == Some(index))
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if view.epoch == epoch
                            && view.current(window, cx)
                            && view
                                .offered(index, &view.input[0].read(cx).value().to_lowercase())
                                .is_some()
                        {
                            view.selected = Some(index);
                            cx.notify();
                        }
                    })),
            );
        }
        let chosen = self
            .selected
            .and_then(|index| self.offered(index, &query))
            .is_some();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .gap_1()
            .child(Label::new("Search").id("mkmacro-picker-search-label"))
            .child(
                Input::new(&self.input[0])
                    .accessibility_id("mkmacro-picker-search")
                    .w_full(),
            )
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        self.button("refresh", "Refresh", !self.loading, cx, |view, _, cx| {
                            view.refresh(cx)
                        }),
                    )
                    .child(self.button(
                        "pick-from-screen",
                        "Pick From Screen",
                        true,
                        cx,
                        |view, window, cx| view.arm_screen_pick(window, cx),
                    )),
            )
            .child(
                div()
                    .id("mkmacro-picker-column-headings")
                    .child(Self::candidate_columns(["Application", "Title", "Class"])),
            )
            .child(rows)
            .child(
                self.footer(cx)
                    .child(self.button(
                        "choose",
                        "Choose Selected Window",
                        chosen,
                        cx,
                        |view, window, cx| view.choose(window, cx),
                    ))
                    .child(
                        self.button("cancel", "Cancel", true, cx, |view, window, cx| {
                            view.finish(None, window, cx);
                        }),
                    ),
            )
            .into_any_element()
    }

    fn preview(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut fields = div()
            .id("mkmacro-picker-criteria")
            .flex()
            .flex_col()
            .gap_2();
        let theme = cx.theme();
        let (border, accent, foreground) = (theme.input, theme.accent, theme.accent_foreground);
        for (index, label) in CRITERIA.into_iter().enumerate() {
            let view = cx.weak_entity();
            let checked = self.criteria[index];
            let indicator = CheckboxIndicator::new()
                .checked(checked)
                .size(px(16.))
                .rounded(px(3.))
                .border_1()
                .border_color(border)
                .when(checked, |square| square.bg(accent).text_color(foreground))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(12.))
                .child(if checked { "✓" } else { "" });
            fields = fields.child(
                div()
                    .id(("mkmacro-picker-criterion-wrapper", index as u64))
                    .h(px(56.))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .gap_1()
                            .items_center()
                            .child(
                                Checkbox::new(("mkmacro-window-criterion", index as u64))
                                    .accessibility_label(label)
                                    .checked(checked)
                                    .child(indicator)
                                    .on_change(move |state, _, window, app| {
                                        let _ = view.update(app, |view, cx| {
                                            if view.current(window, cx) {
                                                view.criteria[index] =
                                                    state == CheckboxState::Checked;
                                                if index == 2 && view.criteria[2] {
                                                    view.criteria[1] = false;
                                                }
                                                cx.notify();
                                            }
                                        });
                                    }),
                            )
                            .child(
                                Label::new(label)
                                    .id(("mkmacro-picker-criterion-label", index as u64))
                                    .text_size(px(13.)),
                            ),
                    )
                    .child(
                        Input::new(&self.input[index + 1])
                            .small()
                            .h(px(24.))
                            .text_size(px(13.))
                            .accessibility_id(format!("mkmacro-picker-criterion-{index}"))
                            .w_full(),
                    ),
            );
        }
        let error = self.matcher(cx).err();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.))
            .gap_2()
            .child(
                div()
                    .id("mkmacro-picker-preview-scroll")
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_h(px(0.))
                    .gap_2()
                    .overflow_y_scroll()
                    .track_scroll(&self.preview_scroll)
                    .child(
                        Label::new("Window Target")
                            .id("mkmacro-picker-preview-heading")
                            .text_size(px(16.)),
                    )
                    .child(fields.flex_shrink_0())
                    .child(
                        Label::new(format!("Process path: {}", self.process_path))
                            .id("mkmacro-picker-process-path")
                            .text_size(px(13.)),
                    )
                    .children(error.as_ref().map(|message| {
                        Label::new(message.clone()).id("mkmacro-picker-validation")
                    })),
            )
            .child(
                self.footer(cx)
                    .child(
                        self.button("back", "Back / Retry", true, cx, |view, window, cx| {
                            view.phase = Phase::List;
                            view.focus_index = None;
                            view.input[0].read(cx).focus_handle(cx).focus(window, cx);
                            cx.notify();
                        }),
                    )
                    .child(
                        self.button("cancel", "Cancel", true, cx, |view, window, cx| {
                            view.finish(None, window, cx);
                        }),
                    )
                    .child(self.button(
                        "use",
                        "Use Target",
                        error.is_none(),
                        cx,
                        |view, window, cx| {
                            if let Ok(matcher) = view.matcher(cx) {
                                view.finish(Some(Selection::Window(matcher)), window, cx);
                            }
                        },
                    )),
            )
            .into_any_element()
    }
}

impl Render for Picker {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.parent_current(cx.entity_id(), cx) {
            if self.popout {
                window.defer(cx, |window, _| window.remove_window());
            }
            return Empty.into_any_element();
        }
        if self.focus_pending && window.is_window_active() {
            self.focus_pending = false;
            if let Some(index) = self.focus_index.take() {
                self.input[index].focus_handle(cx).focus(window, cx);
            } else {
                match &self.phase {
                    Phase::List => self.input[0].focus_handle(cx).focus(window, cx),
                    Phase::ScreenPick(_) | Phase::Preview => self.focus.focus(window, cx),
                }
            }
        }
        if let Some(index) = self
            .input
            .iter()
            .position(|field| field.focus_handle(cx).is_focused(window))
        {
            self.focus_index = Some(index);
        }
        let body = match &self.phase {
            Phase::List if matches!(self.destination.slot, Slot::Launcher(_)) => self.launcher_list(cx),
            Phase::List => self.list(cx),
            Phase::ScreenPick(_) => self.screen_pick_view(cx),
            Phase::Preview => self.preview(cx),
        };
        div()
            .id("mkmacro-window-picker")
            .role(Role::Group)
            .aria_label(self.title())
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .size_full()
            .min_h(px(0.))
            .p_2()
            .pb(px(12.))
            .gap_1()
            .capture_action(
                cx.listener(|view, _: &gpui_kit::base::input::Escape, window, cx| {
                    if view.current(window, cx) {
                        window.prevent_default();
                        cx.stop_propagation();
                        view.finish(None, window, cx);
                    }
                }),
            )
            .capture_key_down(cx.listener(|view, event: &KeyDownEvent, window, cx| {
                if view.launcher_key(event, window, cx) {
                    return;
                }
                if event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                    && !event.is_held
                    && view.current(window, cx)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                    view.finish(None, window, cx);
                }
            }))
            .child(div().flex().child(self.button(
                "rehost",
                if self.popout { "Dock" } else { "Pop Out" },
                true,
                cx,
                |view, window, cx| view.rehost(window, cx),
            )))
            .children(
                self.loading
                    .then(|| Label::new("Loading windows…").id("mkmacro-picker-loading")),
            )
            .children(
                self.error
                    .as_ref()
                    .map(|error| Label::new(error.clone()).id("mkmacro-picker-error")),
            )
            .child(body)
            .into_any_element()
    }
}

impl Picker {
    fn attached_mount(
        &self,
        host: AnyWindowHandle,
        id: EntityId,
        app: &App,
    ) -> Option<MountIdentity> {
        (!self.popout
            && !self.transition
            && self.window_mount.is_current()
            && self.host.window_id() == host.window_id()
            && self.parent_current(id, app))
        .then(|| MountIdentity {
            generation: self.window_mount.generation(),
            session_epoch: self.window_mount.owner_identity(),
        })
    }

    fn focus_frame(
        &self,
        pointer: Option<PointerKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match pointer {
            Some(PointerKind::Resize) if !self.collapsed => self.resize_focus.focus(window, cx),
            _ if self.collapsed || pointer.is_some() => self.title_focus.focus(window, cx),
            _ if !self.focus.contains_focused(window, cx)
                && !self.title_focus.contains_focused(window, cx)
                && !self.resize_focus.is_focused(window) =>
            {
                self.focus.focus(window, cx)
            }
            _ => {}
        }
    }
}

impl RootWindow {
    pub(in crate::gpui_frontend) fn mkmacro_picker_geometry<'a>(
        &self, kind: MacroChildKind, app: &'a App,
    ) -> Option<(&'a MacroGeometry, AnyWindowHandle)> {
        let pane = self.mkmacro_child(EDITOR_KEY, app)?;
        let picker = pane.read(app).window_picker.as_ref()?;
        let view = picker.read(app);
        let geometry = view.geometry.as_ref()?;
        (view.popout && !view.transition && view.geometry_kind() == kind
            && view.parent_current(picker.entity_id(), app)
            && geometry.current(kind, &view.destination.mount, &view.window_mount))
            .then_some((geometry, view.host))
    }

    pub(in crate::gpui_frontend) fn with_mkmacro_picker_geometry<R>(
        &self, kind: MacroChildKind, cx: &mut Context<Self>, f: impl FnOnce(&mut Option<MacroGeometry>) -> R,
    ) -> Option<R> {
        let picker = self.mkmacro_child(EDITOR_KEY, cx)?.read(cx).window_picker.clone()?;
        if picker.read(cx).geometry_kind() != kind { return None; }
        Some(picker.update(cx, |view, _| f(&mut view.geometry)))
    }

    fn attached_mkmacro_picker(&self, app: &App) -> Option<(Entity<Picker>, MountIdentity)> {
        let pane = self.mkmacro_child(EDITOR_KEY, app)?;
        let picker = pane.read(app).window_picker.clone()?;
        let mount = picker
            .read(app)
            .attached_mount(self.root_window?, picker.entity_id(), app)?;
        Some((picker, mount))
    }

    pub(in crate::gpui_frontend) fn mkmacro_picker_mount_current(
        &self,
        mount: MountIdentity,
        app: &App,
    ) -> bool {
        self.attached_mkmacro_picker(app)
            .is_some_and(|(_, current)| current == mount)
    }

    pub(in crate::gpui_frontend) fn focus_mkmacro_picker(
        &self,
        pointer: Option<PointerKind>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((picker, _)) = self.attached_mkmacro_picker(cx) {
            picker.update(cx, |view, cx| view.focus_frame(pointer, window, cx));
        }
    }

    pub(in crate::gpui_frontend) fn mkmacro_picker_resize_focused(
        &self,
        window: &Window,
        app: &App,
    ) -> bool {
        self.attached_mkmacro_picker(app).is_some_and(|(view, _)| {
            let view = view.read(app);
            !view.collapsed && view.resize_focus.is_focused(window)
        })
    }

    pub(in crate::gpui_frontend) fn mkmacro_picker_resize_sizes(
        &self,
    ) -> (
        PreferredWindowSize,
        PreferredWindowSize,
        PreferredWindowSize,
    ) {
        (
            MIN_SIZE,
            MAX_SIZE,
            self.floating_workspace.preferred_size(KEY, picker_default(
                self.mkmacro_picker_size_kind.unwrap_or(MacroChildKind::WindowPicker),
                self.floating_workspace.client_viewport_for(KEY),
            )),
        )
    }

    pub(in crate::gpui_frontend) fn render_mkmacro_window_picker(
        &mut self,
        cx: &mut Context<Self>,
        metrics: multi_launcher::gui::theme::ThemeMetrics,
        palette: multi_launcher::gui::theme::SemanticPalette,
    ) -> Option<AnyElement> {
        let Some((picker, mount)) = self.attached_mkmacro_picker(cx) else {
            self.floating_workspace.unmount(KEY);
            return None;
        };
        let workspace_origin = self.root_scroll.bounds().origin;
        let kind = picker.read(cx).geometry_kind();
        if !self.floating_workspace.is_mounted(KEY, mount) {
            self.floating_workspace.mount(KEY, mount);
            // The two stock pickers share a presentation slot, never a size.
            if self.mkmacro_picker_size_kind != Some(kind) {
                self.floating_workspace.reset_preferred_size(KEY);
                self.mkmacro_picker_size_kind = Some(kind);
            }
            self.seed_macro_child_size(KEY, kind);
        }
        let workspace = &mut self.floating_workspace;
        let collapsed = picker.read(cx).collapsed;
        let caption = picker.read(cx).title();
        let preferred = workspace.preferred_size(KEY, picker_default(kind, workspace.client_viewport_for(KEY)));
        let fitted = workspace.fit_client_window_with_compact_title(
            KEY,
            preferred,
            collapsed.then_some(PreferredWindowSize {
                width: 202.,
                height: TITLE_HEIGHT,
            }),
        )?;
        let movement = workspace.reserve_capture(KEY, mount, PointerKind::Move)?;
        let resize = (!collapsed)
            .then(|| workspace.reserve_capture(KEY, mount, PointerKind::Resize))
            .flatten();
        let title_focus = picker.read(cx).title_focus.clone();
        let resize_focus = picker.read(cx).resize_focus.clone();
        let title_view = picker.downgrade();
        let close_view = title_view.clone();
        let escape_view = title_view.clone();
        let title = div()
            .id("mkmacro-picker-title-text")
            .flex()
            .flex_1()
            .h_full()
            .items_center()
            .justify_center()
            .child(Label::new(caption).text_size(px(metrics.heading_text_size)));
        let title = floating_workspace::pointer_region(
            title,
            movement,
            if collapsed {
                fitted.drag_visible_size()
            } else {
                fitted
            },
            cx,
        );
        let title = div()
            .id("mkmacro-picker-title")
            .track_focus(&title_focus)
            .flex()
            .items_center()
            .flex_shrink_0()
            .h(px(TITLE_HEIGHT))
            .px_1()
            .bg(appearance::to_hsla(palette.control_active_fill))
            .child(
                Button::new("mkmacro-picker-collapse")
                    .label(if collapsed { "▶" } else { "▼" })
                    .accessibility_label(format!("{} {caption}", if collapsed { "Expand" } else { "Collapse" }))
                    .small()
                    .ghost()
                    .w(px(28.))
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if !root.mkmacro_picker_mount_current(mount, cx) {
                            return;
                        }
                        let _ = title_view.update(cx, |view, cx| {
                            if view.current(window, cx) {
                                view.collapsed = !view.collapsed;
                                view.focus_pending = !view.collapsed;
                                if view.collapsed {
                                    view.title_focus.focus(window, cx);
                                }
                                cx.notify();
                            }
                        });
                        cx.notify();
                    })),
            )
            .child(title)
            .child(
                Button::new("mkmacro-picker-close")
                    .label("×")
                    .small()
                    .ghost()
                    .w(px(28.))
                    .accessibility_label(format!("Close {caption}"))
                    .on_click(cx.listener(move |root, _, window, cx| {
                        if root.mkmacro_picker_mount_current(mount, cx) {
                            let _ = close_view.update(cx, |view, cx| {
                                view.finish(None, window, cx);
                            });
                        }
                    })),
            );
        let body = if let Some(resize) = resize {
            let grip = div()
                .id("mkmacro-picker-resize")
                .absolute()
                .bottom_0()
                .right_0()
                .size(px(20.))
                .cursor(CursorStyle::ResizeUpLeftDownRight)
                .role(Role::Button)
                .aria_label(format!("Resize {caption}"))
                .track_focus(&resize_focus)
                .tab_index(0)
                .child(Label::new("↘"))
                .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                    if event.keystroke.modifiers == Modifiers::default()
                        && root.resize_floating_workspace_by_key(
                            KEY,
                            mount,
                            &event.keystroke.key,
                            window,
                            cx,
                        )
                    {
                        cx.stop_propagation();
                    }
                }));
            div()
                .relative()
                .flex()
                .flex_1()
                .min_h(px(0.))
                .child(picker)
                .child(floating_workspace::pointer_region(grip, resize, fitted, cx))
                .into_any_element()
        } else {
            Empty.into_any_element()
        };
        let frame = floating_workspace::floating_frame(
            "mkmacro-window-picker-attached".into(),
            caption,
            fitted.relative_to(workspace_origin),
            appearance::to_hsla(palette.window_surface),
            appearance::to_hsla(palette.control_border),
            metrics.corner_radius,
            title,
            body,
        )
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |root, _, window, cx| {
                root.raise_floating_utility_preserving_child_focus(KEY, mount, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
                let payload = event.drag(cx).clone();
                root.update_floating_workspace_pointer_drag(
                    KEY,
                    &payload,
                    event.event.position,
                    cx,
                );
            },
        ))
        .capture_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
            if event.keystroke.key == "escape"
                && !event.is_held
                && event.keystroke.modifiers == Modifiers::default()
                && root.mkmacro_picker_mount_current(mount, cx)
                && escape_view
                    .update(cx, |view, cx| {
                        (view.title_focus.contains_focused(window, cx)
                            || view.resize_focus.is_focused(window))
                            && view.current(window, cx)
                            && view.finish(None, window, cx)
                    })
                    .unwrap_or(false)
            {
                window.prevent_default();
                cx.stop_propagation();
            }
        }));
        Some(frame.into_any_element())
    }
}

fn visible(window: &WindowCandidate, lower_query: &str) -> bool {
    lower_query.is_empty()
        || [
            &window.title,
            &window.executable,
            &window.class_name,
            &window.process_path,
        ]
        .into_iter()
        .any(|value| value.to_lowercase().contains(lower_query))
}

fn compose(criteria: [bool; 4], values: &[SharedString; 4]) -> Result<MkWindowMatcher, String> {
    let enabled = |index: usize| {
        let text = values[index].trim();
        (criteria[index] && !text.is_empty()).then(|| text.to_owned())
    };
    let title_regex = enabled(2);
    let matcher = MkWindowMatcher {
        process: enabled(0),
        title: if title_regex.is_some() {
            None
        } else {
            enabled(1)
        },
        title_regex,
        class: enabled(3),
    };
    validate_window_matcher(&matcher).map_err(|error| match error.code {
        "invalid_regex" => "Window title regex is invalid.".to_owned(),
        _ => "Enter at least one non-whitespace window criterion.".to_owned(),
    })?;
    Ok(matcher)
}

#[cfg(test)]
mod tests {
    use super::{SharedString, WindowCandidate, compose, visible};

    #[test]
    fn mkmacro_window_picker_matcher_uses_stable_selected_criteria() {
        let values = [
            " fixture.exe ",
            "Parity Matcher A",
            "^Parity Matcher [AB]$",
            "Fixture",
        ]
        .map(SharedString::from);
        let default = compose([true, true, false, false], &values).unwrap();
        assert_eq!(default.process.as_deref(), Some("fixture.exe"));
        assert_eq!(default.title.as_deref(), Some("Parity Matcher A"));
        assert!(default.class.is_none());
        let regex = compose([true, true, true, true], &values).unwrap();
        assert!(regex.title.is_none());
        assert_eq!(regex.title_regex.as_deref(), Some("^Parity Matcher [AB]$"));
        assert_eq!(regex.class.as_deref(), Some("Fixture"));
        assert!(compose([false; 4], &values).is_err());
        let invalid = ["fixture.exe", "Parity Matcher A", "[", ""].map(SharedString::from);
        assert!(compose([true, true, true, false], &invalid).is_err());
    }
    #[test]
    fn mkmacro_window_picker_query_distinguishes_windows_of_same_executable() {
        let candidate = |handle, title: &str| WindowCandidate {
            handle,
            title: title.into(),
            executable: "fixture.exe".into(),
            process_path: r"C:\Parity\fixture.exe".into(),
            class_name: "FixtureClass".into(),
        };
        let a = candidate(1, "Parity Matcher A");
        let b = candidate(2, "Parity Matcher B");
        assert!(visible(&a, "matcher a"));
        assert!(!visible(&b, "matcher a"));
        assert!(visible(&a, "fixture.exe"));
        assert!(visible(&b, "fixture.exe"));
        assert!(visible(&b, "fixtureclass"));
        assert!(visible(&b, r"c:\parity"));
    }
}
