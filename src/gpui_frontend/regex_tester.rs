//! Retained Regex Tester editor backed by the shared matching session.
use super::*;
use super::regex_jump::Control as JumpControl;
use gpui_kit::FontWeight;
use gpui_kit::base::Selectable;
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::select::SelectItem;
use multi_launcher::regex_tester::policy::{NORMAL_PATTERN_BYTES, NORMAL_TEXT_BYTES};
use multi_launcher::regex_tester::{
    CaptureValue, EvaluationResult, MatchCompleteness, MatchId, RegexMatch, RegexSession,
};
use std::time::Instant;

mod selector_jump;
mod reference_category;
pub(super) use selector_jump::Opening;
mod diagnostic;
pub(super) use diagnostic::suspension;
mod highlighting;
mod preview_editor;
mod information;
pub(super) use information::Section;
pub(super) mod floating;
mod transfer;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CaptureChoiceValue {
    revision: u64,
    information_generation: u64,
    match_id: MatchId,
    capture_index: usize,
}

impl CaptureChoiceValue {
    fn belongs_to(self, revision: u64, information_generation: u64, match_id: MatchId) -> bool {
        self.revision == revision
            && self.information_generation == information_generation
            && self.match_id == match_id
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct CaptureChoice {
    value: CaptureChoiceValue,
    title: SharedString,
}

impl SelectItem for CaptureChoice {
    type Value = CaptureChoiceValue;

    fn value(&self) -> &Self::Value {
        &self.value
    }

    fn title(&self) -> SharedString {
        self.title.clone()
    }
}

fn capture_choices(
    revision: u64,
    information_generation: u64,
    matched: &RegexMatch,
) -> Vec<CaptureChoice> {
    matched
        .captures
        .iter()
        .enumerate()
        .map(|(capture_index, capture)| {
            let label = match &capture.name {
                Some(name) => format!("Capture #{} ({name})", capture.group_index),
                None => format!("Capture #{}", capture.group_index),
            };
            CaptureChoice {
                value: CaptureChoiceValue {
                    revision,
                    information_generation,
                    match_id: matched.id,
                    capture_index,
                },
                title: label.into(),
            }
        })
        .collect()
}

fn clamp_capture_index(selected: usize, capture_count: usize) -> usize {
    selected.min(capture_count.saturating_sub(1))
}

fn selected_detail_current(
    view: &RegexWorkspace,
    receipt: &utility_mount::MountReceipt,
    revision: u64,
    information_generation: u64,
    match_id: MatchId,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    receipt.is_current()
        && receipt.matches(&view.mount.receipt)
        && view.showing(Section::SelectedMatch)
        && view.information_change_current(window, cx)
        && view.session.revision() == revision
        && view.information_generation == information_generation
        && view
            .session
            .selected_index()
            .and_then(|index| view.session.matches().get(index))
            .is_some_and(|matched| matched.id == match_id)
}

#[inline(never)]
fn render_match_copy_and_disclosure(
    view: &RegexWorkspace,
    matched: &RegexMatch,
    revision: u64,
    information_generation: u64,
    jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    cx: &mut Context<RegexWorkspace>,
) -> (AnyElement, AnyElement, Option<AnyElement>) {
    let match_id = matched.id;
    let match_key = (revision, match_id);
    let expanded = view.expanded_match_text.contains(&match_key);
    let receipt = view.mount.receipt.clone();
    let owner = cx.entity().downgrade();
    let copy_receipt = receipt.clone();
    let copy_owner = owner.clone();
    let copy = Button::new(SharedString::from(format!(
        "regex-selected-match-copy-{revision}-{}",
        match_id.index()
    )))
    .label("Copy match")
    .disabled(!view.can_change_information() || view.clipboard_pending)
    .on_click(move |_, window, app| {
        let _ = copy_owner.update(app, |view, cx| {
            if selected_detail_current(
                view,
                &copy_receipt,
                revision,
                information_generation,
                match_id,
                window,
                cx,
            ) {
                view.clipboard_action(super::regex_clipboard::Action::Match, window, cx);
            }
        });
    });
    let copy = view.mount.jump.button(copy, JumpControl::CopyMatch, jump_draft.clone(), cx);

    let disclosure_receipt = receipt.clone();
    let disclosure_owner = owner;
    let disclosure = Button::new(SharedString::from(format!(
        "regex-selected-match-text-{revision}-{}",
        match_id.index()
    )))
    .label(if expanded {
        "▾ Full match text"
    } else {
        "▸ Full match text"
    })
    .disabled(!view.can_change_information())
    .on_click(move |_, window, app| {
        let _ = disclosure_owner.update(app, |view, cx| {
            if selected_detail_current(
                view,
                &disclosure_receipt,
                revision,
                information_generation,
                match_id,
                window,
                cx,
            ) {
                if !view.expanded_match_text.remove(&(revision, match_id)) {
                    view.expanded_match_text.insert((revision, match_id));
                }
                cx.notify();
            }
        });
    });
    let disclosure = view.mount.jump.button(disclosure, JumpControl::MatchText, jump_draft, cx);
    let preview = view.mount.previews.match_text(view, cx);
    (copy, disclosure, preview)
}

#[inline(never)]
fn render_selected_capture(
    view: &RegexWorkspace,
    matched: &RegexMatch,
    revision: u64,
    information_generation: u64,
    jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    cx: &mut Context<RegexWorkspace>,
) -> AnyElement {
    let match_id = matched.id;
    let capture_index = view.selected_capture;
    let capture = &matched.captures[capture_index];
    let capture_group = capture.group_index;
    let copy_enabled = matches!(&capture.value, CaptureValue::Matched { .. });
    let receipt = view.mount.receipt.clone();
    let owner = cx.entity().downgrade();
    let copy_receipt = receipt.clone();
    let copy_owner = owner.clone();
    let copy = Button::new(SharedString::from(format!(
        "regex-selected-capture-copy-{revision}-{}-{capture_group}",
        match_id.index()
    )))
    .label("Copy capture")
    .disabled(!copy_enabled || view.clipboard_pending || !view.can_change_information())
    .on_click(move |_, window, app| {
        let _ = copy_owner.update(app, |view, cx| {
            if selected_detail_current(
                view,
                &copy_receipt,
                revision,
                information_generation,
                match_id,
                window,
                cx,
            ) && view.selected_capture == capture_index
                && view
                    .session
                    .selected_index()
                    .and_then(|index| view.session.matches().get(index))
                    .and_then(|matched| matched.captures.get(capture_index))
                    .is_some_and(|capture| {
                        capture.group_index == capture_group
                            && matches!(&capture.value, CaptureValue::Matched { .. })
                    })
            {
                view.clipboard_action(super::regex_clipboard::Action::Capture, window, cx);
            }
        });
    });
    let copy = view.mount.jump.button(copy, JumpControl::CopyCapture, jump_draft.clone(), cx);

    let mut details = div()
        .id("regex-selected-capture-details")
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .id("regex-selected-capture-selector")
                .w(px(220.))
                .max_w_full()
                .child(view.mount.jump.wrap(
                    Select::new(&view.mount.capture_selector)
                        .id("regex-selected-capture")
                        .accessibility_label("Capture group")
                        .menu_max_h(px(210.))
                        .disabled(!view.can_change_information()),
                    super::regex_jump::Role::Capture,
                    jump_draft.clone(),
                    cx,
                )),
        );

    match &capture.value {
        CaptureValue::Unmatched => {
            details = details.child(Label::new("Unmatched optional capture"));
        }
        CaptureValue::Matched { text, span } => {
            details = details.child(Label::new(format!(
                "UTF-8 bytes {}..{} (end exclusive)",
                span.start_byte(),
                span.end_byte()
            )));
            if text.is_empty() {
                details = details.child(Label::new("Matched empty capture"));
            }

            let expanded =
                view.expanded_capture_text
                    .contains(&(revision, match_id, capture_group));
            let disclosure_receipt = receipt;
            let disclosure_owner = owner;
            let disclosure = Button::new(SharedString::from(format!(
                "regex-selected-capture-text-{revision}-{}-{capture_group}",
                match_id.index()
            )))
            .label(if expanded {
                "▾ Full capture text"
            } else {
                "▸ Full capture text"
            })
            .disabled(!view.can_change_information())
            .on_click(move |_, window, app| {
                let _ = disclosure_owner.update(app, |view, cx| {
                    if selected_detail_current(
                        view,
                        &disclosure_receipt,
                        revision,
                        information_generation,
                        match_id,
                        window,
                        cx,
                    ) && view.selected_capture == capture_index
                    {
                        let key = (revision, match_id, capture_group);
                        if !view.expanded_capture_text.remove(&key) {
                            view.expanded_capture_text.insert(key);
                        }
                        cx.notify();
                    }
                });
            });
            details = details.child(view.mount.jump.button(disclosure, JumpControl::CaptureText, jump_draft, cx));
            details = details.children(view.mount.previews.capture_text(view, cx));
        }
    }

    details.child(copy).into_any_element()
}

#[inline(never)]
fn render_selected_match_details(
    view: &RegexWorkspace,
    matched: &RegexMatch,
    revision: u64,
    information_generation: u64,
    jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
    cx: &mut Context<RegexWorkspace>,
) -> AnyElement {
    let (copy, disclosure, preview) =
        render_match_copy_and_disclosure(view, matched, revision, information_generation, jump_draft.clone(), cx);
    let mut details = div()
        .id("regex-selected-match")
        .flex()
        .flex_col()
        .gap_1()
        .child(
            Label::new(format!("Match {}", matched.id.index() + 1)).font_weight(FontWeight::BOLD),
        )
        .child(Label::new(format!(
            "Line {}, column {} (Unicode scalars)",
            matched.location.line, matched.location.column
        )))
        .child(Label::new(format!(
            "UTF-8 bytes {}..{} (end exclusive)",
            matched.span.start_byte(),
            matched.span.end_byte()
        )))
        .when(matched.text.is_empty(), |details| {
            details.child(Label::new("Zero-width match (empty text)"))
        })
        .child(copy)
        .child(disclosure)
        .children(preview);

    if !matched.captures.is_empty() {
        details = details.child(render_selected_capture(
            view,
            matched,
            revision,
            information_generation,
            jump_draft,
            cx,
        ));
    }
    details.into_any_element()
}

use multi_launcher::regex_tester::RegexTestCaseId;
const TITLE: &str = "Regex Tester";

#[derive(Clone, Copy, Debug, Default)]
pub(super) enum EditorFocus {
    #[default]
    Pattern,
    Text,
    Replacement,
    PresetName,
    ReferenceFilter,
    ExamplesFilter,
    CaseLabel(RegexTestCaseId),
    CaseText(RegexTestCaseId),
}

pub(super) fn provider_is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let plugin = multi_launcher::plugins::regex_tester::RegexTesterPlugin;
    search_providers::search_routed(
        [&plugin as &dyn multi_launcher::plugin::Plugin],
        query,
        enabled,
        caps,
    )
    .iter()
    .any(|(name, row)| name == "regex_tester" && row == action)
}

fn gesture_regex_row_current(results: &LauncherSearchResults, query: &str, expected: &LauncherSearchResult, generation: u64,
    enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    let (effective, filters) = multi_launcher::common::query::split_action_filters(query);
    results.resolve_result(generation, 0, query).is_some_and(|row| row == *expected
        && matches!(&row.origin, LauncherResultOrigin::Provider(name) if name == "regex_tester")
        && row.action.args.is_none() && row.action.action == "regex:open"
        && provider_is_current(&effective, &row.action, enabled, caps)
        && multi_launcher::common::query::action_matches_filters(
            &multi_launcher::common::query::ActionFilterMetadata::from_action(&row.action), &filters))
}

impl RootWindow {
    pub(super) fn gesture_regex_open_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> bool {
        !self.plugin_membership_uncertain && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == "regex_tester")
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_regex_row_current(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }
}
fn standalone_close_key(
    popout: bool,
    child_free: bool,
    focused: bool,
    key: &str,
    modifiers: Modifiers,
) -> bool {
    popout
        && child_free
        && focused
        && ((key == "escape" && modifiers == Modifiers::default())
            || (key == "w"
                && modifiers
                    == (Modifiers {
                        control: true,
                        ..Modifiers::default()
                    })))
}

fn navigation_key(
    key: &str,
    modifiers: Modifiers,
    widget_owned: bool,
    independent: bool,
    viewport_owned: bool,
) -> Option<bool> {
    if key != "f3"
        || modifiers.control
        || modifiers.alt
        || modifiers.platform
        || !(widget_owned || independent && viewport_owned)
    {
        return None;
    }
    Some(modifiers.shift)
}
fn timer_current(open: bool, current: u64, expected: u64) -> bool {
    open && current == expected
}
fn pending_timer(
    session: &RegexSession,
    pumping: &mut bool,
    now: Instant,
) -> Option<std::time::Duration> {
    let delay = session.pending_delay(now);
    if delay.is_none() {
        *pumping = false;
    }
    delay
}
pub(super) fn advance_due(session: &mut RegexSession, now: Instant) -> (bool, bool, bool) {
    let previous = session.evaluated_revision();
    let replacement = session.tick(now);
    let main_completed =
        session.evaluated_revision().is_some() && session.evaluated_revision() != previous;
    let cases = session.tick_test_cases(now);
    (main_completed, replacement, cases)
}
fn flag_suffix(flags: multi_launcher::regex_tester::RegexFlags) -> String {
    [
        ('i', flags.case_insensitive),
        ('m', flags.multi_line),
        ('s', flags.dot_matches_new_line),
        ('u', flags.unicode),
        ('x', flags.ignore_whitespace),
    ]
    .into_iter()
    .filter_map(|(letter, enabled)| enabled.then_some(letter))
    .collect()
}

fn preview(text: &str) -> String {
    let mut chars = text.chars();
    let mut output: String = chars.by_ref().take(160).collect();
    if chars.next().is_some() {
        output.push('…');
    }
    if output.is_empty() {
        "(empty)".into()
    } else {
        output
    }
}

fn oversized_pattern_preview(text: &str) -> String {
    let mut end = text.len().min(128);
    while !text.is_char_boundary(end) { end -= 1; }
    let mut preview = text[..end].to_owned();
    if end < text.len() { preview.push('…'); }
    preview
}

fn large_input(bytes: usize, normal: usize, maximum: usize) -> bool {
    bytes > normal && bytes <= maximum
}

fn clear_oversized_pattern(pattern: &mut String, limit: usize) -> bool {
    if pattern.len() <= limit { return false; }
    pattern.clear();
    true
}

pub(super) fn editable_pattern(pattern: &str, limit: usize) -> String {
    if pattern.len() <= limit { pattern.to_owned() } else { String::new() }
}

fn oversized_clear_current(rendered: u64, current: u64, length: usize, limit: usize) -> bool {
    rendered == current && length > limit
}
pub(super) struct RegexMount {
    pub(super) receipt: utility_mount::MountReceipt,
    pub(super) window: AnyWindowHandle,
    pub(super) native: Option<NativeWindow>,
    pub(super) pattern: Entity<InputState>,
    pub(super) text: Entity<TextareaState>,
    highlights: highlighting::Highlights,
    previews: preview_editor::Editors,
    replacement_preview: Option<preview_editor::ReplacementPreview>,
    pub(super) replacement: Entity<TextareaState>,
    pub(super) preset_name: Entity<InputState>,
    pub(super) jump: super::regex_jump::RegexJump,
    pub(super) reference_filter: Entity<InputState>,
    pub(super) examples_filter: Entity<InputState>,
    pub(super) preset_confirmation_focus: FocusHandle,
    pub(super) outer_scroll: ScrollHandle,
    information_scroll: ScrollHandle,
    selector: Entity<SelectState<Vec<selector_jump::Row<Section>>>>,
    information_popup: Rc<RefCell<selector_jump::Popup>>,
    category_selector: Entity<SelectState<Vec<selector_jump::Row<reference_category::Category>>>>,
    category_popup: Rc<RefCell<selector_jump::Popup>>,
    capture_selector: Entity<SelectState<Vec<selector_jump::Row>>>,
    capture_popup: Rc<RefCell<selector_jump::Popup>>,
    capture_choices: Vec<CaptureChoice>,
    pub(super) pattern_geometry: std::rc::Rc<std::cell::Cell<Option<(Bounds<Pixels>, Point<Pixels>)>>>,
    pub(super) case_owner: utility_mount::MountOwner,
    pub(super) case_receipt: utility_mount::MountReceipt,
    pub(super) cases:
        HashMap<multi_launcher::regex_tester::RegexTestCaseId, super::regex_cases::CaseEditor>,
    pub(super) focus: FocusHandle,
    resize: FocusHandle,
    scroll: gpui_kit::UniformListScrollHandle,
    _subscriptions: Vec<Subscription>,
}
pub(super) struct RegexWorkspace {
    pub open: bool,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    pub(super) rehost_requires_activation: bool,
    pub(super) presentation_error: Option<String>,
    pub(super) geometry_error: Option<String>,
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) admission: Arc<RestartAdmission>,
    pub(super) visibility: RootVisibility,
    pub(super) session: RegexSession,
    pub(super) history: super::regex_history::HistoryLane,
    pub(super) presets: super::regex_presets::PresetLane,
    pub(super) inspectors: super::regex_inspectors::InspectorState,
    pub(super) syntax: super::regex_syntax::SyntaxState,
    pub(super) clipboard_pending: bool,
    pub(super) clipboard_epochs: super::regex_clipboard::Epochs,
    pub(super) clipboard_feedback: Option<String>,
    pub(super) selected_capture: usize,
    expanded_match_text: HashSet<(u64, MatchId)>,
    expanded_capture_text: HashSet<(u64, MatchId, usize)>,
    pub(super) information_generation: u64,
    information_open: bool,
    section: Section,
    mount_owner: utility_mount::MountOwner,
    pub(super) mount: RegexMount,
    transfer: Option<transfer::RegexTransfer>,
    gesture_open: Option<GestureRegexOpen>,
    provisional_open: Option<ProvisionalRegexOpen>,
    editor_focus: EditorFocus,
    pub(super) cases_expanded: bool,
    pub(super) cases_error: Option<String>,
    return_focus: Option<FocusHandle>,
    generation: u64,
    pub(super) activation_revision: Arc<AtomicU64>,
    pumping: bool,
}

struct GestureRegexOpen {
    receipt: gesture_query::GestureRegexOpenReceipt,
    source: utility_host::ColdUtilityOrigin,
    focus_lease: Arc<AtomicBool>,
    _focus_guard: Subscription,
}

struct ProvisionalRegexOpen {
    owner: EntityId,
    retained: bool,
    mount: utility_mount::MountReceipt,
}

fn regex_gesture_restore_current<T: PartialEq>(owner: T, current: Option<T>, retired: bool) -> bool {
    current == Some(owner) && retired
}

fn regex_gesture_popup_allowed(mounted: bool, native: bool, modal: bool, prompt: bool, menu: bool) -> bool {
    mounted && native && !modal && !prompt && !menu
}

fn regex_gesture_popup_current(view: &RegexWorkspace, mount: &utility_mount::MountReceipt, native: NativeWindow,
    window: &mut Window, cx: &mut Context<RegexWorkspace>) -> bool {
    let contexts = window.context_stack();
    regex_gesture_popup_allowed(mount.is_current() && mount.matches(&view.mount.receipt) && !view.rehosting
        && !view.clipboard_pending && !view.presets.blocks_host() && view.is_mounted_in(window.window_handle().window_id(), true),
        checked_native_window(window).ok().flatten() == Some(native),
        window.has_active_dialog(cx) || context_stack_has_primary(&contexts, "Dialog") || context_stack_has_primary(&contexts, "AlertDialog"),
        window.has_active_prompt(), context_stack_has_primary(&contexts, "PopupMenu"))
}
impl std::ops::Deref for RegexWorkspace {
    type Target = RegexMount;
    fn deref(&self) -> &Self::Target {
        &self.mount
    }
}
impl std::ops::DerefMut for RegexWorkspace {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.mount
    }
}
pub(super) fn observe_editor_focus(
    focus: &FocusHandle,
    editor: EditorFocus,
    receipt: &utility_mount::MountReceipt,
    window: &mut Window,
    cx: &mut Context<RegexWorkspace>,
) -> Subscription {
    let receipt = receipt.clone();
    let observed = focus.clone();
    cx.on_focus(focus, window, move |view, _, cx| {
        let current = match editor {
            EditorFocus::CaseLabel(id) | EditorFocus::CaseText(id) => {
                view.showing(Section::TestCases) && view.cases_expanded && view.mount.case_receipt.is_current()
                    && view.mount.cases.get(&id).is_some_and(|case| {
                        if matches!(editor, EditorFocus::CaseLabel(_)) {
                            case.label.focus_handle(cx) == observed
                        } else {
                            case.input.focus_handle(cx) == observed
                        }
                    })
            }
            _ => true,
        };
        if current && receipt.matches(&view.mount.receipt) && receipt.is_current() && !view.rehosting {
            view.editor_focus = editor;
        }
    })
}

impl RegexMount {
    fn new(
        window: &mut Window,
        cx: &mut Context<RegexWorkspace>,
        owner: &utility_mount::MountOwner,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        jump_controller: JumpModeController,
        section: Section,
    ) -> Self {
        let receipt = owner.attach();
        let jump = super::regex_jump::RegexJump::new(jump_controller, cx);
        let (selector, information_popup, selector_sub, information_dismiss) =
            information::selector(section, &receipt, jump.core.generation, window, cx);
        let (category_selector, category_popup, category_sub, category_dismiss) =
            reference_category::selector(&receipt, jump.core.generation, window, cx);
        let capture_selector =
            cx.new(|cx| SelectState::new(Vec::<selector_jump::Row>::new(), None, window, cx));
        let (capture_popup, capture_dismiss) =
            selector_jump::bind(&capture_selector, selector_jump::Kind::Capture, receipt.clone(), jump.core.generation, cx);
        let capture_receipt = receipt.clone();
        let capture_sub = selector_jump::subscribe_confirm(
            &capture_selector,
            host,
            cx,
            move |view: &mut RegexWorkspace,
                  selector: &Entity<SelectState<Vec<selector_jump::Row>>>,
                  event: &SelectEvent<Vec<selector_jump::Row>>,
                  window: &mut Window,
                  cx: &mut Context<RegexWorkspace>| {
                if !capture_receipt.is_current()
                    || !capture_receipt.matches(&view.mount.receipt)
                    || view.mount.window.window_id() != window.window_handle().window_id()
                {
                    return;
                }
                if let SelectEvent::Confirm(Some(value)) = event {
                    let value = *value;
                    let current = view
                        .session
                        .selected_index()
                        .and_then(|index| view.session.matches().get(index))
                        .filter(|matched| {
                            value.belongs_to(
                                view.session.revision(),
                                view.information_generation,
                                matched.id,
                            )
                        })
                        .and_then(|matched| matched.captures.get(value.capture_index))
                        .is_some();
                    if selector.entity_id() == view.mount.capture_selector.entity_id()
                        && selector.read(cx).selected_value() == Some(&value)
                        && view.showing(Section::SelectedMatch)
                        && view.information_change_current(window, cx)
                        && view.selector_host_active(window)
                        && current
                    {
                        if view.selected_capture != value.capture_index {
                            view.selected_capture = value.capture_index;
                            view.clipboard_epochs.capture.fetch_add(1, Ordering::AcqRel);
                            cx.notify();
                        }
                    } else {
                        view.sync_capture_selector_for_current_match(window, cx);
                    }
                }
            },
        );
        let case_owner = utility_mount::MountOwner::default();
        let case_receipt = case_owner.attach();
        let pattern =
            cx.new(|cx| InputState::new(window, cx).placeholder("Enter a Rust regex pattern"));
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(5, 12)
                .placeholder("Enter test text")
        });
        let replacement = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 5)
                .placeholder("Replacement")
        });
        let reference_filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search reference"));
        let examples_filter = cx.new(|cx| InputState::new(window, cx).placeholder("Search examples"));
        let reference_receipt = receipt.clone();
        let reference_sub = cx.subscribe(&reference_filter, move |view: &mut RegexWorkspace, input: Entity<InputState>, event: &InputEvent, cx| {
            if reference_receipt.is_current() && view.open && !view.rehosting && !view.admission.is_fenced()
                && !view.presets.has_confirmation() && view.showing(Section::Reference) && matches!(event, InputEvent::Change) {
                let next = input.read(cx).value().to_string();
                if next != view.inspectors.reference_query { view.inspectors.revoke(&view.clipboard_epochs); view.inspectors.reference_query = next; cx.notify(); }
            }
        });
        let examples_receipt = receipt.clone();
        let examples_sub = cx.subscribe(&examples_filter, move |view: &mut RegexWorkspace, input: Entity<InputState>, event: &InputEvent, cx| {
            if examples_receipt.is_current() && view.open && !view.rehosting && !view.admission.is_fenced()
                && !view.presets.has_confirmation() && view.showing(Section::Examples) && matches!(event, InputEvent::Change) {
                let next = input.read(cx).value().to_string();
                if next != view.inspectors.examples_query { view.inspectors.examples_query = next; view.inspectors.revision = view.inspectors.revision.wrapping_add(1); cx.notify(); }
            }
        });
        let preset_name = cx.new(|cx| InputState::new(window, cx).placeholder("Preset name"));
        let preset_receipt = receipt.clone();
        let preset_sub = cx.subscribe(&preset_name, move |view: &mut RegexWorkspace, input: Entity<InputState>, event: &InputEvent, cx| {
            if preset_receipt.is_current() && view.open && !view.rehosting && !view.admission.is_fenced()
                && view.showing(Section::Presets) && view.presets.can_edit_name() && matches!(event, InputEvent::Change) {
                view.presets.name = input.read(cx).value().to_string();
                cx.notify();
            }
        });
        let replacement_receipt = receipt.clone();
        let replacement_sub = cx.subscribe_in(
            &replacement,
            window,
            move |view: &mut RegexWorkspace,
                  input: &Entity<TextareaState>,
                  event: &InputEvent,
                  window: &mut Window,
                  cx: &mut Context<RegexWorkspace>| {
                if replacement_receipt.is_current()
                    && view.showing(Section::Substitution)
                    && view.open
                    && !view.rehosting
                    && !view.admission.is_fenced()
                    && matches!(event, InputEvent::Change)
                {
                    let next = input.read(cx).value().to_string();
                    if next != view.session.draft.replacement {
                        if next.len() > view.session.policy().replacement_bytes
                            && input.focus_handle(cx).is_focused(window)
                        {
                            view.focus.focus(window, cx);
                        }
                        view.session.draft.replacement = next;
                        view.clipboard_epochs.replacement.fetch_add(1, Ordering::AcqRel);
                        view.session.mark_replacement_changed(Instant::now());
                        view.pump(cx);
                        cx.notify();
                    }
                }
            },
        );
        let observer_receipt = receipt.clone();
        let selection_observer = cx.observe(&pattern, move |view: &mut RegexWorkspace, input: Entity<InputState>, cx| {
            if observer_receipt.is_current() && view.open && !view.rehosting && view.showing(Section::Syntax) && !view.presets.has_confirmation() {
                let editor = input.read(cx);
                if editor.value().as_ref() == view.session.draft.pattern.as_str() {
                    let selected = view.session.visualization().and_then(|result| result.tree()).and_then(|tree| tree.best_node_for_selection(editor.selected_range()));
                    let range = editor.selected_range();
                    if view.syntax.selected != selected || view.syntax.editor_selection.as_ref() != Some(&range) {
                        view.syntax.selected = selected;
                        view.syntax.editor_selection = Some(range);
                        cx.notify();
                    }
                }
            }
        });
        let pattern_receipt = receipt.clone();
        let pattern_sub = cx.subscribe_in(
            &pattern,
            window,
            move |view: &mut RegexWorkspace, input: &Entity<InputState>, event: &InputEvent, window, cx| {
                if pattern_receipt.is_current()
                    && view.open
                    && !view.rehosting
                    && !view.admission.is_fenced()
                    && view.session.draft.pattern.len() <= view.session.policy().pattern_bytes
                    && matches!(event, InputEvent::Change)
                {
                    let next = input.read(cx).value().to_string();
                    if next != view.session.draft.pattern {
                        view.clipboard_epochs.pattern.fetch_add(1, Ordering::AcqRel);
                        view.session.draft.pattern = next;
                        if view.session.draft.pattern.len() > view.session.policy().pattern_bytes {
                            input.update(cx, |input, cx| input.set_value("", window, cx));
                        }
                        view.changed(true, cx);
                    }
                }
            },
        );
        let text_receipt = receipt.clone();
        let text_sub = cx.subscribe_in(
            &text,
            window,
            move |view: &mut RegexWorkspace,
                  input: &Entity<TextareaState>,
                  event: &InputEvent,
                  window: &mut Window,
                  cx: &mut Context<RegexWorkspace>| {
                if text_receipt.is_current()
                    && view.open
                    && !view.rehosting
                    && !view.admission.is_fenced()
                    && matches!(event, InputEvent::Change)
                {
                    let next = input.read(cx).value().to_string();
                    if next != view.session.draft.test_text {
                        if next.len() > view.session.policy().text_bytes
                            && input.focus_handle(cx).is_focused(window) {
                            view.focus_anchor(window, cx);
                        }
                        view.clipboard_epochs.source.fetch_add(1, Ordering::AcqRel);
                        view.session.draft.test_text = next;
                        view.changed(false, cx);
                    }
                }
            },
        );
        let focus = cx.focus_handle();
        let focus_receipt = receipt.clone();
        let focus_sub = cx.on_focus_out(&focus, window, move |view: &mut RegexWorkspace, _, _, cx| { if focus_receipt.is_current() { view.retire_jump(cx); } });
        let mut subscriptions = vec![selector_sub, information_dismiss, capture_sub, capture_dismiss, pattern_sub, text_sub, replacement_sub, preset_sub, reference_sub, examples_sub, selection_observer, focus_sub];
        subscriptions.extend([category_sub, category_dismiss]);
        for (handle, editor) in [
            (pattern.focus_handle(cx), EditorFocus::Pattern),
            (text.focus_handle(cx), EditorFocus::Text),
            (replacement.focus_handle(cx), EditorFocus::Replacement),
            (preset_name.focus_handle(cx), EditorFocus::PresetName),
            (reference_filter.focus_handle(cx), EditorFocus::ReferenceFilter),
            (examples_filter.focus_handle(cx), EditorFocus::ExamplesFilter),
        ] {
            subscriptions.push(observe_editor_focus(&handle, editor, &receipt, window, cx));
        }
        Self {
            receipt,
            window: host,
            native,
            pattern,
            text,
            highlights: Default::default(),
            previews: Default::default(),
            replacement_preview: None,
            replacement,
            preset_name,
            jump,
            reference_filter,
            examples_filter,
            preset_confirmation_focus: cx.focus_handle(),
            outer_scroll: ScrollHandle::default(),
            information_scroll: ScrollHandle::default(),
            selector,
            information_popup,
            category_selector,
            category_popup,
            capture_selector,
            capture_popup,
            capture_choices: Vec::new(),
            pattern_geometry: Default::default(),
            case_owner,
            case_receipt,
            cases: HashMap::new(),
            focus,
            resize: cx.focus_handle(),
            scroll: Default::default(),
            _subscriptions: subscriptions,
        }
    }
}
impl RegexWorkspace {
    fn sync_capture_selector(
        &mut self,
        choices: Vec<CaptureChoice>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let choices_changed = self.mount.capture_choices != choices;
        let selected = choices
            .get(self.selected_capture)
            .map(|choice| choice.value);
        let current_selection = self
            .mount
            .capture_selector
            .read(cx)
            .selected_value()
            .copied();
        let selection_changed = current_selection != selected;
        let clear_selection = selected.is_none() && current_selection.is_some();
        if !choices_changed && !selection_changed {
            return;
        }

        self.mount.capture_choices = choices.clone();
        let popup = self.mount.capture_popup.clone();
        if choices_changed {
            popup.borrow_mut().dismiss();
        }
        self.mount.capture_selector.update(cx, |selector, cx| {
            if choices_changed || clear_selection {
                selector.set_items(selector_jump::rows(choices, popup), window, cx);
            }
            if let Some(selected) = selected {
                selector.set_selected_value(&selected, window, cx);
            }
        });
    }

    fn sync_capture_selector_for_current_match(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let revision = self.session.revision();
        let information_generation = self.information_generation;
        let choices = self
            .session
            .selected_index()
            .and_then(|index| self.session.matches().get(index))
            .map(|matched| capture_choices(revision, information_generation, matched))
            .unwrap_or_default();
        self.sync_capture_selector(choices, window, cx);
    }

    fn new(
        window: &mut Window,
        cx: &mut Context<Self>,
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        visibility: RootVisibility,
        history_path: Option<std::path::PathBuf>,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        jump_controller: JumpModeController,
    ) -> Self {
        let mount_owner = utility_mount::MountOwner::default();
        let mount = RegexMount::new(window, cx, &mount_owner, host, native, jump_controller, Section::default());
        Self {
            open: false,
            popout: false,
            rehosting: false,
            rehost_requires_activation: false,
            presentation_error: None,
            geometry_error: None,
            root,
            admission,
            visibility,
            session: RegexSession::default(),
            presets: super::regex_presets::PresetLane::new(history_path.as_ref().map(|path| path.with_file_name("regex_presets.json"))),
            history: super::regex_history::HistoryLane::new(history_path),
            inspectors: super::regex_inspectors::InspectorState::default(),
            syntax: super::regex_syntax::SyntaxState::default(),
            clipboard_pending: false,
            clipboard_epochs: super::regex_clipboard::Epochs::default(),
            clipboard_feedback: None,
            selected_capture: 0,
            expanded_match_text: HashSet::new(),
            expanded_capture_text: HashSet::new(),
            information_generation: 0,
            information_open: true,
            section: Section::default(),
            mount_owner,
            mount,
            transfer: None,
            gesture_open: None,
            provisional_open: None,
            editor_focus: EditorFocus::Pattern,
            cases_expanded: true,
            cases_error: None,
            return_focus: None,
            generation: 0,
            activation_revision: Arc::new(AtomicU64::new(0)),
            pumping: false,
        }
    }
    pub(super) fn replace_mount(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let owns_provisional = self.rehosting && self.provisional_open.as_ref()
            .is_some_and(|open| open.mount.is_current() && open.mount.matches(&self.mount.receipt));
        if self.restore_source_mount(host) {
            if owns_provisional && let Some(open) = self.provisional_open.as_mut() { open.mount = self.mount.receipt.clone(); }
            return;
        }
        let jump_controller = self.mount.jump.core.controller.fresh();
        let owner = utility_mount::MountOwner::default();
        let mount = RegexMount::new(window, cx, &owner, host, native, jump_controller, self.section);
        let pattern = editable_pattern(&self.session.draft.pattern, self.session.policy().pattern_bytes);
        let text = self.session.draft.test_text.clone();
        let replacement = self.session.draft.replacement.clone();
        mount
            .pattern
            .update(cx, |input, cx| input.set_value(pattern, window, cx));
        mount
            .text
            .update(cx, |input, cx| input.set_value(text, window, cx));
        mount
            .replacement
            .update(cx, |input, cx| input.set_value(replacement, window, cx));
        mount.preset_name.update(cx, |input, cx| input.set_value(self.presets.name.clone(), window, cx));
        mount.reference_filter.update(cx, |input, cx| input.set_value(self.inspectors.reference_query.clone(), window, cx));
        mount.examples_filter.update(cx, |input, cx| input.set_value(self.inspectors.examples_query.clone(), window, cx));
        let previous = std::mem::replace(&mut self.mount, mount);
        let previous_owner = std::mem::replace(&mut self.mount_owner, owner);
        if let Some(transfer) = self.transfer.as_mut() {
            transfer.keep_source(previous, previous_owner);
        } else {
            previous_owner.retire();
        }
        if owns_provisional && let Some(open) = self.provisional_open.as_mut() { open.mount = self.mount.receipt.clone(); }
        super::regex_cases::sync_editors(self, window, cx);
    }
    pub(super) fn mount_receipt(&self) -> utility_mount::MountReceipt {
        self.mount.receipt.clone()
    }
    pub(super) fn is_mounted_in(&self, id: WindowId, popout: bool) -> bool {
        self.open
            && self.popout == popout
            && self.mount.receipt.is_current()
            && self.mount.window.window_id() == id
    }
    pub(super) fn reveal_pattern(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.rehosting || self.admission.is_fenced() || !self.mount.receipt.is_current()
            || self.mount.window.window_id() != window.window_handle().window_id() { return; }
        let Some((measured, measured_offset)) = self.mount.pattern_geometry.get() else { return; };
        let scroll = &self.mount.outer_scroll;
        let viewport = scroll.bounds(); let offset = scroll.offset();
        if viewport.size.height <= px(0.) || measured.size.height <= px(0.) { return; }
        let top = measured.top() + offset.y - measured_offset.y;
        let bottom = measured.bottom() + offset.y - measured_offset.y;
        let delta = super::regex_syntax::reveal_delta(f32::from(top), f32::from(bottom), f32::from(viewport.top()), f32::from(viewport.bottom()));
        if delta != 0. { scroll.set_offset(point(offset.x, (offset.y + px(delta)).clamp(-scroll.max_offset().y, px(0.)))); cx.notify(); }
    }
    pub(super) fn focus_anchor(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
    }
    pub(super) fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.is_focused(window) || self.focus.contains_focused(window, cx)
    }
    pub(super) fn focus_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.gesture_open.is_some() {
            if self.rehosting { return; }
            let contexts = window.context_stack();
            let valid = self.popout && self.is_mounted_in(window.window_handle().window_id(), true)
                && window.is_window_active() && !window.has_active_dialog(cx) && !window.has_active_prompt()
                && !context_stack_has_primary(&contexts, "PopupMenu") && !context_stack_has_primary(&contexts, "Dialog")
                && !context_stack_has_primary(&contexts, "AlertDialog")
                && self.native.is_some_and(|native| checked_native_window(window).ok().flatten() == Some(native)
                    && current_foreground_identity() == Some(native.identity))
                && self.root.upgrade().is_some_and(|root| root.update(cx, |root, cx| {
                    self.gesture_open_current(root, cx) && root.regex_source_retained(&self.gesture_open.as_ref().unwrap().source, cx)
                }));
            if !valid { self.rollback_gesture_open(cx); return; }
            let open = self.gesture_open.take().unwrap();
            self.provisional_open = None;
            // Run the stock reopen policy only after the native destination owns the mount.
            self.open = false;
            self.reopen(window, cx, open.source.focus);
            return;
        }
        if self.rehosting {
            self.focus.focus(window, cx);
        } else if self.presets.has_confirmation() {
            self.mount.preset_confirmation_focus.focus(window, cx);
        } else {
            self.restore_editor_focus(window, cx);
        }
    }

    pub(super) fn gesture_open_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open.as_ref().is_none_or(|open| open.receipt.current(root, cx))
            && self.provisional_open.as_ref().is_none_or(|open| open.mount.is_current() && open.mount.matches(&self.mount.receipt)
                && root.regex_view.as_ref().is_some_and(|view| view.entity_id() == open.owner))
    }

    pub(super) fn gesture_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_open_current(root, cx) && self.gesture_open.as_ref().is_none_or(|open| {
            !modal && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack())
                && self.rehosting && open.focus_lease.load(Ordering::Acquire)
                && root.root_window.is_some_and(|host| host.window_id() == window.window_handle().window_id())
                && open.source.host.window_id() == window.window_handle().window_id()
                && checked_native_window(window).ok().flatten() == Some(open.source.native)
                && current_foreground_identity() == Some(open.source.native.identity)
                && window.is_window_active() && open.source.focus.is_focused(window)
                && root.external_owner_is_current(Some(&open.source.focus), window, cx)
        })
    }

    pub(super) fn has_gesture_open(&self) -> bool { self.gesture_open.is_some() }

    pub(super) fn set_hosted_rehosting(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value && !self.popout && self.provisional_open.is_some() { self.rollback_gesture_open(cx); }
    }

    fn rollback_gesture_open(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.provisional_open.take() else { return; };
        if !open.mount.is_current() || !open.mount.matches(&self.mount.receipt) { return; }
        let host = self.mount.window.window_id();
        let native = self.mount.native;
        self.rehosting = false;
        self.shutdown();
        let retired = self.mount.receipt.clone();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                let owns = root.regex_view.as_ref().is_some_and(|view| {
                    let view = view.read(cx);
                    !view.open && !retired.is_current() && retired.matches(&view.mount.receipt)
                });
                if !regex_gesture_restore_current(open.owner, root.regex_view.as_ref().map(|view| view.entity_id()), owns) { return; }
                if !open.retained { root.regex_view = None; }
                panel_stack::retire(&mut root.panel_stack, Panel::RegexTesterDialog);
                if root.regex_popup.as_ref().is_some_and(|popup| popup.window.window_id() == host && popup.native == native)
                    && let Some(popup) = root.regex_popup.take() {
                    let retiring = RetiringHashWindow { window: popup.window, native_window: popup.native };
                    root.regex_retiring.push(retiring);
                    let weak = cx.entity().downgrade();
                    cx.spawn(async move |_, cx| {
                        if remove_and_wait_for_hash_window(cx, retiring).await {
                            let _ = weak.update(cx, |root, _| root.regex_retiring.retain(|item| item.window.window_id() != retiring.window.window_id()));
                        }
                    }).detach();
                }
                cx.notify();
            });
        }).detach();
    }
    fn restore_editor_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let target = match self.editor_focus {
            EditorFocus::Pattern if self.session.draft.pattern.len() <= self.session.policy().pattern_bytes => Some(self.pattern.focus_handle(cx)),
            EditorFocus::Text if self.session.draft.test_text.len() <= self.session.policy().text_bytes =>
                Some(self.text.focus_handle(cx)),
            EditorFocus::Replacement if self.showing(Section::Substitution) && self.session.draft.replacement.len() <= self.session.policy().replacement_bytes =>
                Some(self.replacement.focus_handle(cx)),
            EditorFocus::PresetName if self.showing(Section::Presets) && self.presets.can_edit_name() => Some(self.preset_name.focus_handle(cx)),
            EditorFocus::ReferenceFilter if self.showing(Section::Reference) => Some(self.reference_filter.focus_handle(cx)),
            EditorFocus::ExamplesFilter if self.showing(Section::Examples) => Some(self.examples_filter.focus_handle(cx)),
            EditorFocus::CaseLabel(id) if self.showing(Section::TestCases) && self.cases_expanded => self.cases.get(&id).map(|case| case.label.focus_handle(cx)),
            EditorFocus::CaseText(id) if self.showing(Section::TestCases) && self.cases_expanded => self.cases.get(&id).map(|case| case.input.focus_handle(cx)),
            _ => None,
        };
        if let Some(target) = target { target.focus(window, cx); }
        else if self.session.draft.pattern.len() <= self.session.policy().pattern_bytes { self.pattern.focus_handle(cx).focus(window, cx); }
        else { self.focus.focus(window, cx); }
    }
    pub(super) fn finish_popout_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.is_focused(window) {
            self.focus_editor(window, cx);
        }
    }
    pub(super) fn finish_dock_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.is_focused(window)
            && self
                .mount
                .native
                .is_some_and(|native| current_foreground_identity() == Some(native.identity))
        {
            self.focus_editor(window, cx);
        }
    }
    fn request_rehost(&mut self, popout: bool, cx: &mut Context<Self>) {
        self.request_rehost_with_activation(popout, false, cx);
    }
    fn request_rehost_passively(&mut self, popout: bool, cx: &mut Context<Self>) {
        self.request_rehost_with_activation(popout, true, cx);
    }
    fn request_rehost_with_activation(
        &mut self,
        popout: bool,
        passive: bool,
        cx: &mut Context<Self>,
    ) {
        if !self.open || self.rehosting || self.clipboard_pending || self.presets.blocks_host() || self.admission.is_fenced() || self.popout == popout {
            return;
        }
        let source = self.mount.receipt.clone();
        let gesture = self.mount.native.map(|source| hash_dock::Gesture {
            source,
            foreground_authorized: !passive && native_window_is_valid(source)
                && current_foreground_identity() == Some(source.identity),
            visibility_revision: self.visibility.request_revision.load(Ordering::Acquire),
        });
        self.presentation_error = None;
        self.rehost_requires_activation = gesture.is_some_and(|gesture| gesture.foreground_authorized);
        self.retire_jump(cx);
        self.rehosting = true;
        self.activation_revision.fetch_add(1, Ordering::AcqRel);
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_regex_rehost(popout, gesture, source, cx)
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn changed(&mut self, cases_changed: bool, cx: &mut Context<Self>) {
        self.clipboard_epochs.main_changed(cases_changed);
        self.finish_prepared_change(cx);
    }
    pub(super) fn finish_prepared_change(&mut self, cx: &mut Context<Self>) {
        self.session.mark_changed(Instant::now());
        self.pump(cx);
        cx.notify();
    }
    pub(super) fn pump(&mut self, cx: &mut Context<Self>) {
        if self.pumping || !self.open || self.session.pending_delay(Instant::now()).is_none() {
            return;
        }
        self.pumping = true;
        let generation = self.generation;
        let owner = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            loop {
                let delay = match owner.update(cx, |view, _| {
                    if !timer_current(view.open, view.generation, generation) {
                        None
                    } else {
                        pending_timer(&view.session, &mut view.pumping, Instant::now())
                    }
                }) {
                    Ok(Some(delay)) => delay,
                    _ => break,
                };
                cx.background_executor().timer(delay).await;
                let more = owner
                    .update(cx, |view, cx| {
                        if !timer_current(view.open, view.generation, generation) {
                            return false;
                        }
                        let (main, replacement, cases) = advance_due(&mut view.session, Instant::now());
                        if main {
                            view.clipboard_epochs.matches.fetch_add(1, Ordering::AcqRel);
                            view.clipboard_epochs.selection.fetch_add(1, Ordering::AcqRel);
                            view.clipboard_epochs.capture.fetch_add(1, Ordering::AcqRel);
                            view.expanded_match_text.clear();
                            view.expanded_capture_text.clear();
                            let capture_count = view
                                .session
                                .selected_index()
                                .and_then(|index| view.session.matches().get(index))
                                .map_or(0, |matched| matched.captures.len());
                            view.selected_capture =
                                clamp_capture_index(view.selected_capture, capture_count);
                            super::regex_syntax::reconcile(view, cx);
                            view.record_accepted_history(cx);
                        }
                        if replacement { view.clipboard_epochs.replacement.fetch_add(1, Ordering::AcqRel); }
                        if cases { view.clipboard_epochs.cases.fetch_add(1, Ordering::AcqRel); }
                        let more = view.session.pending_delay(Instant::now()).is_some();
                        if !more {
                            view.pumping = false;
                        }
                        cx.notify();
                        more
                    })
                    .unwrap_or(false);
                if !more {
                    break;
                }
            }
        })
        .detach();
    }
    fn reopen(&mut self, window: &mut Window, cx: &mut Context<Self>, origin: FocusHandle) {
        if !self.open {
            if !self.mount.receipt.is_current() {
                self.replace_mount(self.mount.window, self.mount.native, window, cx);
            }
            self.generation = self.generation.wrapping_add(1);
            self.open = true;
            self.return_focus = Some(origin);
            self.session.ensure_initial_evaluation(Instant::now());
            self.pump(cx);
        }
        self.focus_editor(window, cx);
        cx.notify();
    }
    pub(super) fn shutdown(&mut self) {
        self.mount.jump.core.controller.retire();
        self.presets.cancel_confirmation();
        self.open = false;
        self.gesture_open = None;
        self.provisional_open = None;
        self.activation_revision.fetch_add(1, Ordering::AcqRel);
        self.mount_owner.retire();
        self.abandon_transfer();
        self.generation = self.generation.wrapping_add(1);
        self.pumping = false;
    }
    pub(super) fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .root
            .upgrade()
            .is_some_and(|root| root.read(cx).structured_pins.saved(Panel::RegexTesterDialog))
        {
            return;
        }
        if self.presets.cancel_confirmation() { self.focus_anchor(window, cx); cx.notify(); return; }
        if !self.open || self.rehosting || self.clipboard_pending || self.presets.busy() {
            return;
        }
        let popout = self.popout;
        if popout {
            let _ = self
                .root
                .update(cx, |root, cx| root.drain_regex_native_geometry(cx, true));
        }
        let restore = window.is_window_active() && self.owns_focus(window, cx);
        self.shutdown();
        let _ = self.root.update(cx, |root, cx| {
            panel_stack::retire(&mut root.panel_stack, Panel::RegexTesterDialog);
            root.floating_workspace.unmount(floating::KEY);
            cx.notify();
            if popout {
                if let Some(popup) = root.regex_popup.take() {
                    let retiring = RetiringHashWindow {
                        window: popup.window,
                        native_window: popup.native,
                    };
                    root.regex_retiring.push(retiring);
                    let weak = cx.entity().downgrade();
                    cx.spawn(async move |_, cx| {
                        if remove_and_wait_for_hash_window(cx, retiring).await {
                            let _ = weak.update(cx, |root, _| {
                                root.regex_retiring.retain(|item| {
                                    item.window.window_id() != retiring.window.window_id()
                                })
                            });
                        }
                    })
                    .detach();
                }
            }
        });
        if restore && !popout {
            if let Some(focus) = self.return_focus.take() {
                focus.focus(window, cx);
            }
        }
        cx.notify();
    }
    pub(super) fn draft(&self) -> Option<multi_launcher::regex_tester::RegexDraft> {
        (self.session.draft != multi_launcher::regex_tester::RegexDraft::default())
            .then(|| self.session.draft.clone())
    }
    fn selection_changed(&mut self) {
        self.clipboard_epochs.selection.fetch_add(1, Ordering::AcqRel);
        self.clipboard_epochs.capture.fetch_add(1, Ordering::AcqRel);
    }
    pub(super) fn select_exact_match(&mut self, revision: u64, id: multi_launcher::regex_tester::MatchId, cx: &mut Context<Self>) -> bool {
        if !self.open || !self.showing(Section::Matches) || self.rehosting || self.admission.is_fenced() || self.presets.has_confirmation() || self.session.evaluated_revision() != Some(revision) { return false; }
        let Some(index) = super::regex_jump::exact_match_index(&self.session, revision, id) else { return false; };
        self.selection_changed();
        self.session.select_match(index);
        self.reveal_selected_text(cx);
        cx.notify(); true
    }
    fn navigate(&mut self, backwards: bool, cx: &mut Context<Self>) {
        if self.rehosting || self.admission.is_fenced() || self.presets.has_confirmation() {
            return;
        }
        if self.session.matches().is_empty() { return; }
        self.selection_changed();
        if if backwards {
            self.session.previous_match()
        } else {
            self.session.next_match()
        } {
            self.reveal_selected_text(cx);
            if let Some(index) = self.session.selected_index() {
                self.scroll
                    .scroll_to_item(index, gpui_kit::ScrollStrategy::Nearest);
            }
            cx.notify();
        }
    }
}
impl Render for RegexWorkspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_highlights(cx);
        div()
            .id(if self.popout { "regex-popout-scroll" } else { "regex-attached-scroll" })
            .size_full()
            .min_h(px(0.))
            .overflow_y_scroll()
            .track_scroll(&self.mount.outer_scroll)
            .child(self.render_body(window, cx))
            .into_any_element()
    }
}

// Erase each control group before composing the workspace. Keeping Kit's
// typed builders in a single unoptimized frame exhausts the Windows UI stack.
impl RegexWorkspace {
    #[inline(never)]
    fn render_flags(&self, jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>, cx: &mut Context<Self>) -> AnyElement {
        let render_receipt = self.mount.receipt.clone();
        let flags = self.session.draft.flags;
        let metrics = appearance::current(cx).metrics;
        let mut flag_row = div()
            .flex()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(Label::new("Flags"));
        for (index, flag, label, hint, selected) in [
            (0, "i", "i · case insensitive", "Case insensitive", flags.case_insensitive),
            (1, "m", "m · multi-line", "Multiline: ^ and $ match line boundaries", flags.multi_line),
            (
                2,
                "s",
                "s · dot matches newline",
                "Dot matches newline",
                flags.dot_matches_new_line,
            ),
            (3, "u", "u · Unicode", "Unicode character classes and matching", flags.unicode),
            (4, "x", "x · ignore whitespace", "Ignore pattern whitespace and allow comments", flags.ignore_whitespace),
        ] {
            let owner = cx.entity().downgrade();
            let receipt = render_receipt.clone();
            let control = JumpControl::Flag(index);
            flag_row = flag_row.child(self.mount.jump.wrap(
                Checkbox::new(SharedString::from(format!("regex-flag-{index}")))
                    .track_focus(&self.mount.jump.control_focus(control, cx))
                    .when(self.mount.jump.core.controller.enabled(), |checkbox| {
                        checkbox.min_h(px(super::jump_mode::jump_badge_height(metrics)))
                            .pr(px(super::jump_mode::jump_badge_width(1, metrics) + 2.))
                    })
                    .checked(selected)
                    .disabled(self.rehosting || self.admission.is_fenced())
                    .accessibility_label(label)
                    .tooltip(move |_, cx| cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(hint)).into())
                    .on_change(move |state, _, _, app| {
                        let _ = owner.update(app, |view, cx| {
                            if !receipt.is_current()
                                || !view.open
                                || view.rehosting
                                || view.admission.is_fenced()
                            {
                                return;
                            }
                            let value = state == CheckboxState::Checked;
                            match index {
                                0 => view.session.draft.flags.case_insensitive = value,
                                1 => view.session.draft.flags.multi_line = value,
                                2 => view.session.draft.flags.dot_matches_new_line = value,
                                3 => view.session.draft.flags.unicode = value,
                                _ => view.session.draft.flags.ignore_whitespace = value,
                            }
                            view.changed(true, cx);
                        });
                    })
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .child(
                                CheckboxIndicator::new()
                                    .checked(selected)
                                    .size(px(16.0))
                                    .border_1()
                                    .child(if selected { "✓" } else { "" }),
                            )
                            .child(
                                Label::new(flag)
                                    .id(SharedString::from(format!("regex-flag-label-{index}"))),
                            ),
                    ),
                super::regex_jump::Role::Control(control),
                jump_draft.clone(),
                cx,
            ));
        }
        flag_row.into_any_element()
    }

    #[inline(never)]
    fn render_host_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let rehost_receipt = self.mount.receipt.clone();
        let close_receipt = self.mount.receipt.clone();
        div()
            .flex()
            .flex_shrink_0()
            .gap_2()
            .child(
                Button::new("regex-rehost")
                    .label(if self.popout { "Dock" } else { "Pop Out" })
                    .disabled(
                        self.rehosting || self.clipboard_pending || self.presets.blocks_host(),
                    )
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if rehost_receipt.is_current() {
                            view.request_rehost(!view.popout, cx);
                        }
                    })),
            )
            .child(
                Button::new("regex-close")
                    .label("Close")
                    .disabled(self.clipboard_pending || self.presets.busy())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if close_receipt.is_current() {
                            view.close(window, cx);
                        }
                    })),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn render_info_controls(&self, jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>, cx: &mut Context<Self>) -> AnyElement {
        let info_receipt = self.mount.receipt.clone();
        let visualize_receipt = self.mount.receipt.clone();
        div()
            .flex()
            .flex_shrink_0()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(Label::new("Engine: Rust regex · all matches"))
            .child(self.mount.jump.button(
                self.mount.jump.compact_button("regex-information-toggle", cx)
                    .label(if self.information_open {
                        "Hide info"
                    } else {
                        "Show info"
                    })
                    .tooltip("Show or hide match information")
                    .disabled(!self.can_change_information())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if info_receipt.is_current() && info_receipt.matches(&view.mount.receipt) {
                            view.toggle_information(window, cx);
                        }
                    })),
                JumpControl::Toggle,
                jump_draft.clone(),
                cx,
            ))
            .child(self.mount.jump.button(
                self.mount.jump.compact_button("regex-visualize", cx)
                    .label("Visualize")
                    .tooltip("Inspect the current pattern as a syntax tree")
                    .disabled(!self.can_change_information())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if visualize_receipt.is_current() && visualize_receipt.matches(&view.mount.receipt) {
                            view.show_information(Section::Syntax, window, cx);
                        }
                    })),
                JumpControl::Visualize,
                jump_draft,
                cx,
            ))
            .into_any_element()
    }

    #[inline(never)]
    fn render_pattern(
        &self,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let limit = self.session.policy().pattern_bytes;
        if self.session.draft.pattern.len() > limit {
            let receipt = self.mount.receipt.clone();
            let epoch = self.clipboard_epochs.pattern.load(Ordering::Acquire);
            return div().flex().flex_col().flex_shrink_0().gap_1()
                .child(Label::new(format!("Pattern retained ({} bytes), above the {limit}-byte evaluation limit.", self.session.draft.pattern.len())))
                .child(Label::new(oversized_pattern_preview(&self.session.draft.pattern)).id("regex-pattern-oversize-preview"))
                .child(self.mount.jump.button(self.mount.jump.compact_button("regex-pattern-clear", cx).label("Clear pattern")
                    .disabled(self.rehosting || self.admission.is_fenced())
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if !receipt.is_current() || !receipt.matches(&view.mount.receipt)
                            || !view.information_change_current(window, cx) || !window.is_window_active()
                            || !oversized_clear_current(epoch, view.clipboard_epochs.pattern.load(Ordering::Acquire),
                                view.session.draft.pattern.len(), view.session.policy().pattern_bytes) { return; }
                        let limit = view.session.policy().pattern_bytes;
                        if !clear_oversized_pattern(&mut view.session.draft.pattern, limit) { return; }
                        view.clipboard_epochs.pattern.fetch_add(1, Ordering::AcqRel);
                        view.mount.pattern.update(cx, |input, cx| input.set_value("", window, cx));
                        view.changed(true, cx);
                        view.mount.pattern.focus_handle(cx).focus(window, cx);
                    })), JumpControl::ClearPattern, jump_draft, cx))
                .into_any_element();
        }
        let pattern_geometry = self.mount.pattern_geometry.clone();
        let geometry_receipt = self.mount.receipt.clone();
        let geometry_host = self.mount.window;
        let geometry_scroll = self.mount.outer_scroll.clone();
        div()
            .flex()
            .flex_shrink_0()
            .items_center()
            .gap_2()
            .child(Label::new("Pattern"))
            .when(large_input(self.session.draft.pattern.len(), NORMAL_PATTERN_BYTES, limit), |row| {
                row.child(
                    div().id("regex-pattern-large-warning")
                        .tooltip(move |_, cx| {
                            cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(format!(
                                "Pattern exceeds the normal 1 KiB range. Evaluation is limited to {limit} bytes."
                            ))).into()
                        })
                        .child(Label::new("Large").id("regex-pattern-large-label").text_color(cx.theme().warning)),
                )
            })
            .child(Label::new("/").id("regex-pattern-open-delimiter"))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w(px(0.))
                    .child(
                        self.mount.jump.wrap(
                            Input::new(&self.pattern)
                                .disabled(self.rehosting || self.admission.is_fenced())
                                .aria_label("Pattern"),
                            super::regex_jump::Role::Pattern,
                            jump_draft.clone(),
                            cx,
                        ),
                    )
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                if geometry_receipt.is_current()
                                    && window.window_handle().window_id()
                                        == geometry_host.window_id()
                                {
                                    pattern_geometry.set(Some((bounds, geometry_scroll.offset())));
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    ),
            )
            .child(Label::new(format!(
                "/{}",
                flag_suffix(self.session.draft.flags)
            )))
            .into_any_element()
    }

    #[inline(never)]
    fn render_test_editor(
        &self,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let clear_source_receipt = self.mount.receipt.clone();
        let clear_source_epoch = self.clipboard_epochs.source.load(Ordering::Acquire);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .min_h(px(0.))
            .child(Label::new("Input / test text"))
            .when(
                large_input(self.session.draft.test_text.len(), NORMAL_TEXT_BYTES, self.session.policy().text_bytes),
                |column| column.child(
                    Label::new("Large input: above the normal 16 KiB range.")
                        .id("regex-input-large-warning")
                        .text_color(cx.theme().warning),
                ),
            )
            .when(
                self.session.draft.test_text.len() <= self.session.policy().text_bytes,
                |element| {
                    element.child(
                        self.mount.jump.wrap(
                            div().relative().size_full().child(Textarea::new(&self.text)
                                .readonly(self.rehosting || self.admission.is_fenced())
                                .h_full()
                                .aria_label("Test Text"))
                                .children(self.mount.highlights.overlay(&self.text)),
                            super::regex_jump::Role::Text,
                            jump_draft.clone(),
                            cx,
                        ),
                    )
                },
            )
            .when(
                self.session.draft.test_text.len() > self.session.policy().text_bytes,
                |element| {
                    element.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(Label::new(format!(
                                "Test Text retained ({} bytes), above the evaluation limit.",
                                self.session.draft.test_text.len()
                            )))
                            .child(
                                Label::new(preview(&self.session.draft.test_text))
                                    .id("regex-test-text-oversize-preview"),
                            )
                            .child(
                                self.mount.jump.button(self.mount.jump.compact_button("regex-test-text-clear", cx)
                                    .label("Clear Test Text")
                                    .disabled(self.rehosting || self.admission.is_fenced())
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        if clear_source_receipt.is_current()
                                            && clear_source_receipt.matches(&view.mount.receipt)
                                            && view.information_change_current(window, cx) && window.is_window_active()
                                            && oversized_clear_current(clear_source_epoch,
                                                view.clipboard_epochs.source.load(Ordering::Acquire),
                                                view.session.draft.test_text.len(), view.session.policy().text_bytes)
                                        {
                                            view.session.draft.test_text.clear();
                                            view.clipboard_epochs
                                                .source
                                                .fetch_add(1, Ordering::AcqRel);
                                            view.mount.text.update(cx, |input, cx| {
                                                input.set_value("", window, cx)
                                            });
                                            view.changed(false, cx);
                                            view.mount.text.focus_handle(cx).focus(window, cx);
                                        }
                                    })), JumpControl::ClearText, jump_draft.clone(), cx),
                            ),
                    )
                },
            )
            .into_any_element()
    }

    #[inline(never)]
    fn render_matches(
        &self,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let render_receipt = self.mount.receipt.clone();
        let revision = self.session.revision();
        let count = self.session.matches().len();
        if count == 0 {
            return Label::new(self.match_summary()).into_any_element();
        }
        let owner = cx.entity().downgrade();
        let rows_receipt = render_receipt.clone();
        let row_draft = jump_draft.clone();
        let rows = gpui_kit::uniform_list("regex-match-rows", count, move |range, _, app| {
            let Some(view) = owner.upgrade() else {
                return Vec::<AnyElement>::new();
            };
            let state = view.read(app);
            if !rows_receipt.is_current() || !state.open || !state.showing(Section::Matches) || state.session.revision() != revision {
                return Vec::new();
            }
            range
                .filter_map(|index| {
                    let item = state.session.matches().get(index)?;
                    let preview = super::regex_substitution::utf8_prefix(&item.text, 80)
                        .replace('\r', "␍")
                        .replace('\n', "↵");
                    let label = format!(
                        "#{} · {}:{} · {}",
                        index + 1,
                        item.location.line,
                        item.location.column,
                        if preview.is_empty() { "(zero width)" } else { &preview }
                    );
                    let id = item.id;
                    let evaluated = state.session.evaluated_revision()?;
                    let focus = row_draft
                        .as_ref()
                        .map(|_| state.mount.jump.row_focus(evaluated, id, app));
                    let target = owner.clone();
                    let receipt = rows_receipt.clone();
                    let button = Button::new(SharedString::from(format!(
                        "regex-select-{revision}-{index}"
                    )))
                    .small()
                    .selected(state.session.selected_index() == Some(index))
                    .label(label)
                    .on_click(move |_, _, app| {
                        let _ = target.update(app, |view, cx| {
                            if receipt.is_current() {
                                view.select_exact_match(evaluated, id, cx);
                            }
                        });
                    });
                    let button = if let Some(focus) = focus {
                        state.mount.jump.wrap(
                            button.track_focus(&focus),
                            super::regex_jump::Role::Match(evaluated, id),
                            row_draft.clone(),
                            app,
                        )
                    } else {
                        button.into_any_element()
                    };
                    Some(
                        div()
                            .id(SharedString::from(format!(
                                "regex-match-{revision}-{index}"
                            )))
                            .h(px(32.0))
                            .child(button)
                            .into_any_element(),
                    )
                })
                .collect()
        })
        .track_scroll(&self.scroll)
        .flex_1()
        .min_h(px(0.));
        rows.into_any_element()
    }

    #[inline(never)]
    fn render_selected_match(&mut self, jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let revision = self.session.revision();
        let information_generation = self.information_generation;
        let selected_stamp = self.session.selected_index().and_then(|index| {
            self.session
                .matches()
                .get(index)
                .map(|matched| (index, matched.id, matched.captures.len()))
        });
        if let Some((_, _, capture_count)) = selected_stamp {
            let next = clamp_capture_index(self.selected_capture, capture_count);
            if next != self.selected_capture {
                self.selected_capture = next;
                self.clipboard_epochs.capture.fetch_add(1, Ordering::AcqRel);
            }
        }
        let choices = selected_stamp
            .and_then(|(index, _, _)| self.session.matches().get(index))
            .map(|matched| capture_choices(revision, information_generation, matched))
            .unwrap_or_default();
        self.sync_capture_selector(choices, window, cx);

        self.sync_preview_editors(window, cx);
        let Some((index, _, _)) = selected_stamp else {
            return div()
                .id("regex-selected-match")
                .flex()
                .flex_col()
                .gap_1()
                .child(Label::new(self.match_summary()))
                .into_any_element();
        };
        let Some(matched) = self.session.matches().get(index) else {
            return Label::new(self.match_summary()).into_any_element();
        };
        render_selected_match_details(self, matched, revision, information_generation, jump_draft, cx)
    }

    fn match_summary(&self) -> String {
        match self.session.result() {
            None => "Evaluating…".to_owned(),
            Some(EvaluationResult::InvalidPattern(_)) => "Invalid pattern".to_owned(),
            Some(EvaluationResult::Suspended(reason)) => {
                format!("Evaluation paused: {}", suspension(reason))
            }
            Some(EvaluationResult::Success {
                matches,
                completeness,
            }) => match completeness {
                MatchCompleteness::Complete => format!("{} matches", matches.len()),
                MatchCompleteness::Truncated { at_least, .. } => {
                    format!("At least {at_least} matches; showing {}", matches.len())
                }
            },
        }
    }

    #[inline(never)]
    fn render_navigation(
        &self,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let previous_receipt = self.mount.receipt.clone();
        let next_receipt = previous_receipt.clone();
        let count = self.session.matches().len();
        let summary = self.match_summary();
        let status = if let Some(index) = self.session.selected_index() {
            let displayed = if matches!(self.session.result(), Some(EvaluationResult::Success {
                completeness: MatchCompleteness::Truncated { .. }, ..
            })) { " displayed" } else { "" };
            format!("Match {} of {count}{displayed}", index + 1)
        } else {
            summary.clone()
        };
        div()
            .flex()
            .flex_shrink_0()
            .gap_2()
            .child(
                self.mount.jump.wrap(
                    self.mount.jump.compact_button("regex-previous", cx)
                        .label("Previous")
                        .tooltip("Previous match (Shift+F3)")
                        .track_focus(&self.mount.jump.previous)
                        .disabled(count == 0)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if previous_receipt.is_current() {
                                view.navigate(true, cx);
                            }
                        })),
                    super::regex_jump::Role::Previous,
                    if count > 0 { jump_draft.clone() } else { None },
                    cx,
                ),
            )
            .child(
                self.mount.jump.wrap(
                    self.mount.jump.compact_button("regex-next", cx)
                        .label("Next")
                        .tooltip("Next match (F3)")
                        .track_focus(&self.mount.jump.next)
                        .disabled(count == 0)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            if next_receipt.is_current() {
                                view.navigate(false, cx);
                            }
                        })),
                    super::regex_jump::Role::Next,
                    if count > 0 { jump_draft.clone() } else { None },
                    cx,
                ),
            )
            .child(
                div().id("regex-status").role(Role::Status).min_w(px(0.))
                    .tooltip(move |_, cx| {
                        cx.new(|_| gpui_kit::component::tooltip::Tooltip::new(summary.clone())).into()
                    })
                    .child(Label::new(status).id("regex-status-text").truncate()),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn render_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.sync_replacement_preview(window, cx);
        if !self.showing(Section::SelectedMatch) {
            self.mount.previews = Default::default();
        }
        let scope = super::regex_jump::Scope::new(self, cx);
        let popup = self.selector_popup_open(cx);
        // A reload can complete while a published row owns keyboard focus.
        // Transfer it before begin drops that generation's handles.
        if popup.is_none() && self.mount.jump.retiring_row_focus(scope, window)
            && self.is_mounted_in(window.window_handle().window_id(), self.popout)
            && self.selector_host_active(window)
            && !window.has_active_dialog(cx) && !window.has_active_prompt()
        {
            self.focus_anchor(window, cx);
        }
        self.mount.jump.set_popup(popup);
        let jump_draft = self.mount.jump.begin(scope, window);
        let jump_publisher = jump_draft.clone().map(|draft| {
            self.mount.jump.publish(
                draft,
                self.mount.receipt.clone(),
                self.mount.window.window_id(),
                scope,
                cx,
            )
        });
        let render_receipt = self.mount.receipt.clone();
        let escape_receipt = render_receipt.clone();
        let key_receipt = render_receipt.clone();
        let host_controls = self.render_host_controls(cx);
        let info_controls = self.render_info_controls(jump_draft.clone(), cx);
        let pattern = self.render_pattern(jump_draft.clone(), cx);
        let flags = self.render_flags(jump_draft.clone(), cx);
        let diagnostic = diagnostic::render(self);
        let editor = self.render_editor(jump_draft.clone(), window, cx);
        let navigation = self.render_navigation(jump_draft, cx);
        div()
            .id("regex-workspace")
            .key_context("RegexUtilityWindow")
            // The scroll handle measures its direct child, including the editor
            // minimum and wrapped controls, even in a short attached host.
            .flex_none()
            .h_auto()
            .min_h_full()
            .track_focus(&self.focus)
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .capture_action(cx.listener(
                move |view, _: &gpui_kit::base::input::Escape, window, cx| {
                    let contexts = window.context_stack();
                    if escape_receipt.is_current()
                        && view.open
                        && view.focus.contains_focused(window, cx)
                        && !window.has_active_dialog(cx)
                        && !context_stack_has_primary(&contexts, "PopupMenu")
                        && !context_stack_has_primary(&contexts, "List")
                        && !context_stack_has_primary(&contexts, "Dialog")
                        && !context_stack_has_primary(&contexts, "AlertDialog")
                    {
                        view.close(window, cx);
                        cx.stop_propagation();
                    }
                },
            ))
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if window.default_prevented() {
                    return;
                }
                let contexts = window.context_stack();
                let child_free = !window.has_active_dialog(cx)
                    && !context_stack_has_primary(&contexts, "PopupMenu")
                    && !context_stack_has_primary(&contexts, "List")
                    && !context_stack_has_primary(&contexts, "Dialog")
                    && !context_stack_has_primary(&contexts, "AlertDialog");
                if key_receipt.is_current()
                    && view.open
                    && !view.rehosting
                    && child_free
                    && !window.has_active_prompt()
                    && view.contains_focus(window, cx)
                    && event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                    && view.presets.has_confirmation()
                {
                    if !event.is_held {
                        if view.mount.jump.core.controller.is_active() {
                            view.retire_jump(cx);
                        } else {
                            view.focus_anchor(window, cx);
                            view.presets.cancel_confirmation();
                            cx.notify();
                        }
                    }
                    cx.stop_propagation();
                    return;
                }
                if key_receipt.is_current()
                    && event.is_held
                    && view.open
                    && child_free
                    && standalone_close_key(
                        view.popout,
                        child_free,
                        view.contains_focus(window, cx),
                        &event.keystroke.key,
                        event.keystroke.modifiers,
                    )
                {
                    cx.stop_propagation();
                    return;
                }
                let input_owns_escape = event.keystroke.key == "escape"
                    && (view.pattern.focus_handle(cx).is_focused(window)
                        || view.text.focus_handle(cx).is_focused(window)
                        || view.mount.replacement.focus_handle(cx).is_focused(window)
                        || view.mount.preset_name.focus_handle(cx).is_focused(window)
                        || super::regex_cases::editor_focused(view, window, cx));
                if key_receipt.is_current()
                    && !input_owns_escape
                    && view.open
                    && view.popout
                    && !view.rehosting
                    && !view.admission.is_fenced()
                    && standalone_close_key(
                        view.popout,
                        child_free,
                        view.contains_focus(window, cx),
                        &event.keystroke.key,
                        event.keystroke.modifiers,
                    )
                {
                    view.close(window, cx);
                    cx.stop_propagation();
                    return;
                }
                if key_receipt.is_current()
                    && view.open
                    && !view.rehosting
                    && !view.admission.is_fenced()
                    && child_free
                    && !window.has_active_prompt()
                    && !view.presets.has_confirmation()
                    && window.is_window_active()
                    && view.is_mounted_in(window.window_handle().window_id(), view.popout)
                    && let Some(backwards) = navigation_key(
                        &event.keystroke.key, event.keystroke.modifiers,
                        view.contains_focus(window, cx), view.popout, window.is_window_active(),
                    )
                {
                    view.navigate(backwards, cx);
                    cx.stop_propagation();
                }
            }))
            .child(host_controls)
            .child(info_controls)
            .child(pattern)
            .child(flags)
            .children(diagnostic)
            .child(editor)
            .child(navigation)
            .children(self.history.diagnostic.as_ref().map(|message| {
                div().id("regex-history-warning").role(Role::Alert).child(
                    Label::new(format!("Regex history: {message}"))
                        .id("regex-history-warning-text"),
                )
            }))
            .children(
                self.presentation_error
                    .as_ref()
                    .map(|message| Label::new(message.clone())),
            )
            .children(
                self.geometry_error
                    .as_ref()
                    .map(|message| Label::new(message.clone())),
            )
            .children(jump_publisher)
            .into_any_element()
    }
}

impl RootWindow {
    #[cfg(windows)]
    pub(super) fn open_gesture_regex(&mut self, receipt: gesture_query::GestureRegexOpenReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        if !receipt.current(self, cx) || self.root_window.is_none_or(|host| host.window_id() != window.window_handle().window_id())
            || checked_native_window(window).ok().flatten() != Some(native) || current_foreground_identity() != Some(native.identity)
            || !window.is_window_active() || window.has_active_dialog(cx) || window.has_active_prompt()
            || self.root_menu_or_dialog_open(&window.context_stack()) || !self.query.focus_handle(cx).is_focused(window)
            || !self.external_owner_is_current(Some(&focus), window, cx) { return; }
        let source = utility_host::ColdUtilityOrigin { host: window.window_handle(), native, focus: focus.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire) };
        let existing = self.regex_view.clone();
        if let Some(popup) = &self.regex_popup {
            let (Some(view), Some(target)) = (existing, popup.native) else { return; };
            let state = view.read(cx);
            if state.rehosting || state.clipboard_pending || state.presets.blocks_host() || !state.is_mounted_in(popup.window.window_id(), true)
                || !checked_hash_popup_visible(target) { return; }
            let mount = state.mount_receipt();
            let activation = state.activation_revision.clone();
            let popup_window = popup.window;
            let target_current = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                regex_gesture_popup_current(view, &mount, target, window, cx)
            }).unwrap_or(false);
            if !target_current || !receipt.current(self, cx) || !self.regex_view.as_ref().is_some_and(|v| v.entity_id() == view.entity_id())
                || !self.regex_popup.as_ref().is_some_and(|p| p.window.window_id() == popup_window.window_id() && p.native == Some(target))
                || self.native_window != Some(native) || checked_native_window(window).ok().flatten() != Some(native)
                || current_foreground_identity() != Some(native.identity) || !window.is_window_active()
                || window.has_active_dialog(cx) || window.has_active_prompt() || self.root_menu_or_dialog_open(&window.context_stack())
                || !focus.is_focused(window) || !self.external_owner_is_current(Some(&focus), window, cx) { return; }
            let Some(permit) = self.restart_admission.admit() else { return; };
            if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
                && receipt.claim_admitted()) != Some(true) { return; }
            let serial = activation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
            let source_dialog_clear = !window.has_active_dialog(cx);
            let source_window: &Window = &*window;
            let app: &App = &*cx;
            if !source_dialog_clear || !activate_for_secondary_window_if(&activation, serial, target, Some(native.identity), &||
                mount.is_current() && receipt.current(self, app) && !source_window.has_active_prompt()
                    && !self.root_menu_or_dialog_open(&source_window.context_stack()) && focus.is_focused(source_window)
                    && self.external_owner_is_current(Some(&focus), source_window, app)) { return; }
            let root = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                let current = root.update(cx, |root, cx| receipt.current(root, cx) && root.regex_source_retained(&source, cx)
                    && root.regex_view.as_ref().is_some_and(|v| v.entity_id() == view.entity_id())
                    && root.regex_popup.as_ref().is_some_and(|p| p.window.window_id() == popup_window.window_id() && p.native == Some(target)))
                    .unwrap_or(false);
                if !current || !mount.is_current() || activation.load(Ordering::Acquire) != serial
                    || current_foreground_identity() != Some(target.identity) { return; }
                let _ = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                    if regex_gesture_popup_current(view, &mount, target, window, cx) && window.is_window_active()
                        && current_foreground_identity() == Some(target.identity) { view.focus_editor(window, cx); }
                });
            }).detach();
            return;
        }
        if existing.as_ref().is_some_and(|view| {
            let view = view.read(cx);
            view.rehosting || view.gesture_open.is_some() || view.clipboard_pending || view.presets.blocks_host()
                || (view.open && !view.is_mounted_in(window.window_handle().window_id(), false))
        }) { return; }
        let Some(permit) = self.restart_admission.admit() else { return; };
        if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
            && receipt.claim_admitted()) != Some(true) { return; }
        let fresh = existing.as_ref().is_none_or(|view| !view.read(cx).open);
        if !fresh {
            let view = existing.unwrap();
            view.update(cx, |view, cx| view.focus_editor(window, cx));
            self.raise_attached_regex(&view, window, cx);
            panel_stack::promote(&mut self.panel_stack, Panel::RegexTesterDialog);
            cx.notify();
            return;
        }
        let popout = multi_launcher::settings::UtilityToolKey::parse("regex-tester").ok()
            .and_then(|key| self.utility_presentations.preference(key)).unwrap_or(RememberedPresentation::Popout)
            == RememberedPresentation::Popout;
        let Some(root_window) = self.root_window else { return; };
        let retained = existing.is_some();
        let view = if let Some(view) = existing { view } else {
            let root = cx.entity().downgrade();
            let admission = self.restart_admission.clone();
            let visibility = self.root_visibility.clone();
            let history_path = Some(self.app_data_root.path().join("regex_history.json"));
            cx.new(|cx| RegexWorkspace::new(window, cx, root, admission, visibility, history_path,
                root_window, Some(native), self.search_jump_mode.fresh()))
        };
        view.update(cx, |view, cx| {
            if retained { view.replace_mount(root_window, Some(native), window, cx); }
            view.popout = false;
            if !popout { view.reopen(window, cx, focus.clone()); return; }
            view.open = true;
            view.rehosting = true;
            view.rehost_requires_activation = true;
            view.activation_revision.fetch_add(1, Ordering::AcqRel);
        });
        self.regex_view = Some(view.clone());
        panel_stack::promote(&mut self.panel_stack, Panel::RegexTesterDialog);
        if !popout {
            self.raise_attached_regex(&view, window, cx);
            cx.notify();
            return;
        }
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        let mount = view.update(cx, |view, cx| {
            view.provisional_open = Some(ProvisionalRegexOpen { owner: cx.entity().entity_id(), retained, mount: view.mount.receipt.clone() });
            view.gesture_open = Some(GestureRegexOpen { receipt, source: source.clone(), focus_lease: lease, _focus_guard: focus_guard });
            view.mount.receipt.clone()
        });
        // The cold host checks the source through its window handle. The
        // Gesture caller still leases that window until this method returns.
        cx.spawn(async move |root, cx| {
            let _permit = permit;
            let _ = root.update(cx, |root, cx| {
                let current = mount.is_current() && root.regex_popup.is_none()
                    && root.regex_view.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
                    && source.host.update(cx, |_, window, app| {
                        let modal = window.has_active_dialog(app);
                        let state = view.read(app);
                        state.rehosting && state.is_mounted_in(source.host.window_id(), false) && state.mount.native == Some(source.native)
                            && mount.matches(&state.mount.receipt)
                            && state.provisional_open.as_ref().is_some_and(|open| open.owner == view.entity_id() && open.mount.matches(&mount))
                            && state.gesture_open.is_some() && state.gesture_source_current(root, window, app, modal)
                    }).unwrap_or(false);
                if current {
                    root.start_hosted_rehost::<RegexWorkspace>(true, None, mount.clone(), None, Some(source), cx);
                }
                view.update(cx, |view, cx| {
                    if mount.is_current() && mount.matches(&view.mount.receipt) && !view.popout
                        && view.provisional_open.as_ref().is_some_and(|open| open.owner == cx.entity().entity_id() && open.mount.matches(&mount))
                        && (!current || !view.rehosting) {
                        view.rehosting = false;
                        view.rollback_gesture_open(cx);
                    }
                });
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn mount_pinned_regex(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.regex_view.is_some() {
            return;
        }
        let Some(root_window) = self.root_window else {
            return;
        };
        let root = cx.entity().downgrade();
        let admission = self.restart_admission.clone();
        let visibility = self.root_visibility.clone();
        #[cfg(windows)]
        let history_path = Some(self.app_data_root.path().join("regex_history.json"));
        #[cfg(not(windows))]
        let history_path = None;
        let native = self.native_window;
        let view = cx.new(|cx| {
            RegexWorkspace::new(
                window,
                cx,
                root,
                admission,
                visibility,
                history_path,
                root_window,
                native,
                self.search_jump_mode.fresh(),
            )
        });
        view.update(cx, |view, cx| {
            view.open = true;
            view.session.ensure_initial_evaluation(Instant::now());
            view.pump(cx);
        });
        self.regex_view = Some(view.clone());
        self.sync_regex_workspace_mount(cx);
        panel_stack::ensure(&mut self.panel_stack, Panel::RegexTesterDialog);
        let popout = multi_launcher::settings::UtilityToolKey::parse("regex-tester")
            .ok()
            .and_then(|key| self.utility_presentations.preference(key))
            .unwrap_or(RememberedPresentation::Popout)
            == RememberedPresentation::Popout;
        if popout {
            view.update(cx, |view, cx| view.request_rehost_passively(true, cx));
        }
    }

    pub(super) fn open_regex_tester(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced()
            || self
                .regex_view
                .as_ref()
                .is_some_and(|view| view.read(cx).rehosting)
        {
            return;
        }
        if let (Some(popup), Some(view), Some(root_native)) =
            (&self.regex_popup, &self.regex_view, self.native_window)
        {
            let Some(native) = popup.native else {
                return;
            };
            if current_foreground_identity() != Some(root_native.identity) {
                return;
            }
            let Some(permit) = self.restart_admission.admit() else {
                return;
            };
            let popup_window = popup.window;
            let view = view.clone();
            let receipt = view.read(cx).mount_receipt();
            let guard = view.read(cx).activation_revision.clone();
            let revision = guard.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
            let worker = guard.clone();
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                cx.background_executor()
                    .spawn(async move {
                        activate_for_secondary_window(
                            &worker,
                            revision,
                            native,
                            Some(root_native.identity),
                        );
                    })
                    .await;
                if !receipt.is_current()
                    || guard.load(Ordering::Acquire) != revision
                    || current_foreground_identity() != Some(native.identity)
                {
                    return;
                }
                let _ = update_kit_window_content(popup_window, &view, cx, |view, window, cx| {
                    if receipt.is_current() && view.popout && !view.rehosting {
                        view.focus_editor(window, cx);
                    }
                });
            })
            .detach();
            return;
        }
        let Some(root_window) = self.root_window else {
            return;
        };
        let root = cx.entity().downgrade();
        let admission = self.restart_admission.clone();
        let visibility = self.root_visibility.clone();
        #[cfg(windows)]
        let history_path = Some(self.app_data_root.path().join("regex_history.json"));
        #[cfg(not(windows))]
        let history_path = None;
        let native = self.native_window;
        let view = self.regex_view.clone().unwrap_or_else(|| {
            cx.new(|cx| {
                RegexWorkspace::new(
                    window,
                    cx,
                    root,
                    admission,
                    visibility,
                    history_path,
                    root_window,
                    native,
                    self.search_jump_mode.fresh(),
                )
            })
        });
        let origin = self.query.focus_handle(cx);
        let was_open = view.read(cx).open;
        view.update(cx, |view, cx| {
            if !view.open {
                view.popout = false;
                view.replace_mount(root_window, native, window, cx);
            }
            view.reopen(window, cx, origin);
        });
        self.regex_view = Some(view.clone());
        let popout = multi_launcher::settings::UtilityToolKey::parse("regex-tester")
            .ok()
            .map(|key| {
                self.utility_presentations
                    .preference(key)
                    .unwrap_or(RememberedPresentation::Popout)
                    == RememberedPresentation::Popout
            })
            .unwrap_or(true);
        if !was_open && popout {
            view.update(cx, |view, cx| view.request_rehost(true, cx));
        }
        self.raise_attached_regex(&view, window, cx);
        panel_stack::promote(&mut self.panel_stack, Panel::RegexTesterDialog);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn large_input_warnings_end_at_the_active_recovery_threshold() {
        use super::{NORMAL_PATTERN_BYTES, NORMAL_TEXT_BYTES, large_input};
        let policy = multi_launcher::regex_tester::EvaluationPolicy::default();
        for (normal, maximum) in [
            (NORMAL_PATTERN_BYTES, policy.pattern_bytes),
            (NORMAL_TEXT_BYTES, policy.text_bytes),
        ] {
            assert!(!large_input(normal, normal, maximum));
            assert!(large_input(normal + 1, normal, maximum));
            assert!(large_input(maximum, normal, maximum));
            assert!(!large_input(maximum + 1, normal, maximum));
            assert!(!large_input(normal, normal, normal - 1));
        }
    }

    #[test]
    fn gesture_regex_requires_exact_first_stock_row_and_routed_membership() {
        use super::{gesture_regex_row_current, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults};
        use multi_launcher::plugin::Plugin;
        use multi_launcher::plugins::regex_tester::RegexTesterPlugin;
        use std::collections::{HashMap, HashSet};
        for query in ["regex", "REGEX", "  ReGeX\t", "kind:regex regex"] {
            let (effective, _) = multi_launcher::common::query::split_action_filters(query);
            let row = LauncherSearchResult { action: RegexTesterPlugin.search(&effective).remove(0),
                origin: LauncherResultOrigin::Provider("regex_tester".into()), display_label: None, hide_description: false };
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 3;
            results.actions = vec![row.clone(), row.clone()];
            assert!(gesture_regex_row_current(&results, query, &row, 3, None, None));
            assert!(!gesture_regex_row_current(&results, query, &row, 2, None, None));
            assert!(!gesture_regex_row_current(&results, "regex extra", &row, 3, None, None));
            assert!(!gesture_regex_row_current(&results, query, &row, 3, Some(&HashSet::new()), None));
            let caps = HashMap::from([("regex_tester".into(), Vec::new())]);
            assert!(!gesture_regex_row_current(&results, query, &row, 3, None, Some(&caps)));
            let mut forged = row.clone();
            forged.display_label = Some("Other".into());
            assert!(!gesture_regex_row_current(&results, query, &forged, 3, None, None));
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            results.actions[0] = forged.clone();
            assert!(!gesture_regex_row_current(&results, query, &forged, 3, None, None));
            forged = row.clone();
            forged.action.action = "regex:replace".into();
            results.actions[0] = forged.clone();
            assert!(!gesture_regex_row_current(&results, query, &forged, 3, None, None));
        }
    }

    #[test]
    fn gesture_regex_popup_and_rollback_require_current_unblocked_mount() {
        use super::{regex_gesture_popup_allowed, regex_gesture_restore_current};
        assert!(regex_gesture_popup_allowed(true, true, false, false, false));
        for flags in [(false, true, false, false, false), (true, false, false, false, false),
            (true, true, true, false, false), (true, true, false, true, false), (true, true, false, false, true)] {
            assert!(!regex_gesture_popup_allowed(flags.0, flags.1, flags.2, flags.3, flags.4));
        }
        assert!(regex_gesture_restore_current(1, Some(1), true));
        assert!(!regex_gesture_restore_current(1, Some(2), true));
        assert!(!regex_gesture_restore_current(1, Some(1), false));
    }

    #[::core::prelude::v1::test]
    fn oversized_pattern_preview_and_editor_respect_byte_limit() {
        let exact = "éé";
        assert_eq!(super::editable_pattern(exact, 4), exact);
        assert_eq!(super::editable_pattern("ééx", 4), "");
        let text = format!("{}érest", "a".repeat(127));
        assert_eq!(super::oversized_pattern_preview(&text), format!("{}…", "a".repeat(127)));
        assert_eq!(super::oversized_pattern_preview(exact), exact);
    }

    #[::core::prelude::v1::test]
    fn explicit_clear_preserves_threshold_and_invalidates_pending_pattern_copy() {
        use std::sync::atomic::Ordering;
        let epochs = super::super::regex_clipboard::Epochs::default();
        let pending = epochs.pattern.load(Ordering::Acquire);
        let mut pattern = "éé".to_owned();
        assert!(!super::clear_oversized_pattern(&mut pattern, 4));
        assert_eq!(pattern, "éé");
        assert!(super::clear_oversized_pattern(&mut pattern, 3));
        epochs.pattern.fetch_add(1, Ordering::AcqRel);
        epochs.main_changed(true);
        assert!(pattern.is_empty());
        assert_ne!(pending, epochs.pattern.load(Ordering::Acquire));
    }

    #[::core::prelude::v1::test]
    fn rendered_oversized_clear_cannot_remove_a_replacement() {
        assert!(super::oversized_clear_current(7, 7, 5, 4));
        assert!(!super::oversized_clear_current(7, 8, 9, 4));
        assert!(!super::oversized_clear_current(7, 7, 4, 4));
    }

    use super::{
        Modifiers, advance_due, capture_choices, clamp_capture_index, pending_timer, preview,
        provider_is_current, standalone_close_key, timer_current,
    };
    use multi_launcher::plugin::Plugin;
    use multi_launcher::plugins::regex_tester::RegexTesterPlugin;
    use multi_launcher::regex_tester::{CaptureValue, EvaluationResult, RegexSession};
    use std::time::{Duration, Instant};
    #[test]
    fn regex_navigation_keys_require_owned_focus_or_active_independent_viewport() {
        use super::navigation_key;
        let plain = Modifiers::default();
        let shift = Modifiers { shift: true, ..plain };
        assert_eq!(navigation_key("f3", plain, true, false, false), Some(false));
        assert_eq!(navigation_key("f3", shift, true, false, false), Some(true));
        assert_eq!(navigation_key("f3", plain, false, true, true), Some(false));
        assert_eq!(navigation_key("f3", shift, false, true, true), Some(true));
        assert_eq!(navigation_key("f3", plain, false, false, true), None);
        assert_eq!(navigation_key("f3", plain, false, true, false), None);
        for modifiers in [
            Modifiers { control: true, ..plain },
            Modifiers { alt: true, ..plain },
            Modifiers { platform: true, ..plain },
            Modifiers { control: true, ..shift },
        ] {
            assert_eq!(navigation_key("f3", modifiers, true, true, true), None);
        }
        assert_eq!(navigation_key("f2", plain, true, true, true), None);
    }
    #[test]
    fn standalone_close_keys_respect_child_and_exact_modifiers() {
        let ctrl = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        assert!(standalone_close_key(
            true,
            true,
            true,
            "escape",
            Modifiers::default()
        ));
        assert!(!standalone_close_key(true, true, true, "escape", ctrl));
        assert!(!standalone_close_key(
            true,
            false,
            true,
            "escape",
            Modifiers::default()
        ));
        assert!(standalone_close_key(true, true, true, "w", ctrl));
        assert!(!standalone_close_key(false, true, true, "w", ctrl));
        assert!(!standalone_close_key(true, false, true, "w", ctrl));
        assert!(!standalone_close_key(true, true, false, "w", ctrl));
        assert!(!standalone_close_key(
            true,
            true,
            true,
            "w",
            Modifiers {
                shift: true,
                ..ctrl
            }
        ));
    }
    #[test]
    fn retained_regex_session_survives_mount_replacement() {
        let owner = super::utility_mount::MountOwner::default();
        let first = owner.attach();
        let mut session = RegexSession::default();
        session.draft.pattern = "(é)".into();
        session.draft.test_text = "é".into();
        let now = Instant::now();
        session.mark_changed(now);
        let revision = session.revision();
        let replacement = owner.attach();
        assert!(!first.is_current());
        assert!(replacement.is_current());
        assert_eq!(session.revision(), revision);
        assert!(session.tick(now + Duration::from_millis(200)));
        assert_eq!(session.matches()[0].text, "é");
        assert_eq!(session.draft.pattern, "(é)");
    }
    #[test]
    fn selected_match_capture_choice_is_labeled_scoped_and_retained_when_valid() {
        let mut session = RegexSession::default();
        session.draft.pattern = "(a)?(?P<empty>b*)".into();
        session.draft.test_text = String::new();
        let now = Instant::now();
        session.mark_changed(now);
        assert!(session.tick(now + Duration::from_millis(200)));
        let matched = &session.matches()[0];
        let revision = session.revision();
        let information_generation = 17;
        let choices = capture_choices(revision, information_generation, matched);

        assert_eq!(choices[0].title.as_ref(), "Capture #1");
        assert_eq!(choices[1].title.as_ref(), "Capture #2 (empty)");
        assert!(
            choices[0]
                .value
                .belongs_to(revision, information_generation, matched.id)
        );
        assert!(!choices[0].value.belongs_to(
            revision,
            information_generation,
            multi_launcher::regex_tester::MatchId::new(matched.id.index() + 1)
        ));
        assert!(!choices[0].value.belongs_to(
            revision,
            information_generation.wrapping_add(1),
            matched.id
        ));
        assert!(!choices[0].value.belongs_to(
            revision.wrapping_add(1),
            information_generation,
            matched.id
        ));
        assert!(matches!(
            &matched.captures[0].value,
            CaptureValue::Unmatched
        ));
        assert!(matches!(
            &matched.captures[1].value,
            CaptureValue::Matched { text, span } if text.is_empty() && span.is_empty()
        ));
        assert_eq!(clamp_capture_index(1, 2), 1);
        assert_eq!(clamp_capture_index(1, 1), 0);
        assert_eq!(clamp_capture_index(1, 0), 0);
    }
    #[test]
    fn exact_regex_provider_respects_query_action_and_capabilities() {
        let plugin = RegexTesterPlugin;
        let action = plugin.search("ReGeX").pop().unwrap();
        assert!(provider_is_current("ReGeX", &action, None, None));
        assert!(!provider_is_current("regex extra", &action, None, None));
        assert!(!provider_is_current(
            "regex",
            &action,
            Some(&std::collections::HashSet::new()),
            None
        ));
        let disabled = std::collections::HashMap::from([("regex_tester".to_owned(), Vec::new())]);
        assert!(!provider_is_current(
            "regex",
            &action,
            None,
            Some(&disabled)
        ));
    }
    #[test]
    fn shared_session_preserves_capture_kind_and_navigation_across_debounce() {
        let mut session = RegexSession::default();
        session.draft.pattern = "(a)?(b*)".into();
        session.draft.test_text = "b".into();
        let now = Instant::now();
        session.mark_changed(now);
        assert!(session.result().is_none());
        assert!(!session.tick(now));
        assert!(session.tick(now + Duration::from_millis(200)));
        assert!(matches!(
            session.result(),
            Some(EvaluationResult::Success { .. })
        ));
        let captures = &session.matches()[0].captures;
        assert!(matches!(&captures[0].value, CaptureValue::Unmatched));
        assert!(matches!(&captures[1].value, CaptureValue::Matched { text, .. } if text == "b"));
        let original = session.draft.test_text.clone();
        assert!(session.next_match());
        assert!(session.previous_match());
        assert_eq!(session.draft.test_text, original);
        assert!(timer_current(true, 7, 7));
        assert!(!timer_current(false, 7, 7));
        assert!(!timer_current(true, 8, 7));
    }
    #[test]
    fn grouped_due_work_keeps_primary_match_and_history_revision_stable() {
        use multi_launcher::regex_tester::{
            RegexTestCaseExpectation, RegexTestCaseStatus, SubstitutionEvaluationResult,
        };
        let now = Instant::now();
        let mut session = RegexSession::default();
        session.draft.pattern = "a".into();
        session.draft.test_text = "aa".into();
        session.mark_changed(now);
        assert!(advance_due(&mut session, now + Duration::from_millis(200)).0);
        session.select_match(1);
        let revision = session.revision();
        session.set_substitution_enabled(true, now);
        session.draft.replacement = "b".into();
        session.mark_replacement_changed(now);
        assert!(!advance_due(&mut session, now + Duration::from_millis(200)).0);
        assert!(
            matches!(session.substitution_result(), Some(SubstitutionEvaluationResult::Success(result)) if result.output == "bb")
        );
        assert_eq!(session.revision(), revision);
        assert_eq!(session.selected_index(), Some(1));
        let id = session
            .draft
            .test_cases
            .add(None, "a".into(), RegexTestCaseExpectation::Match)
            .unwrap();
        session.mark_test_cases_changed(now);
        assert!(!advance_due(&mut session, now + Duration::from_millis(200)).0);
        assert!(
            session
                .test_case_evaluation()
                .unwrap()
                .results
                .iter()
                .any(|result| result.case_id == id && result.status == RegexTestCaseStatus::Pass)
        );
        assert_eq!(session.revision(), revision);
        assert_eq!(session.selected_index(), Some(1));
    }
    #[test]
    fn oversized_then_valid_releases_timer_and_evaluates_new_source() {
        let now = Instant::now();
        let mut session = RegexSession::default();
        session.draft.pattern = "a".into();
        session.mark_changed(now);
        let mut pumping = true;
        session.draft.test_text = "x".repeat(64 * 1024 + 1);
        session.mark_changed(now);
        assert!(matches!(
            session.result(),
            Some(EvaluationResult::Suspended(_))
        ));
        assert!(pending_timer(&session, &mut pumping, now).is_none());
        assert!(!pumping);
        session.draft.test_text = "a".into();
        session.mark_changed(now);
        assert!(session.pending_delay(now).is_some());
        assert!(session.tick(now + Duration::from_millis(200)));
        assert!(matches!(
            session.result(),
            Some(EvaluationResult::Success { .. })
        ));
    }
    #[test]
    fn exact_route_is_typed_regex_command() {
        let action = RegexTesterPlugin.search("regex").pop().unwrap();
        let route = super::super::parse_installed_search_invocation(
            action,
            multi_launcher::commands::ActivationSource::Enter,
        )
        .unwrap();
        assert_eq!(route.route, super::super::InstalledSearchRoute::RegexTester);
    }
    #[test]
    fn preview_distinguishes_empty_and_clips_at_unicode_boundaries() {
        assert_eq!(preview(""), "(empty)");
        assert_eq!(preview(&"é".repeat(161)), format!("{}…", "é".repeat(160)));
    }
}
