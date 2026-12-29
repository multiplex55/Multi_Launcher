//! Window-local case editors backed by the retained RegexSession.
use super::regex_jump::{Control, Role};
use super::regex_tester::{EditorFocus, RegexWorkspace, Section, observe_editor_focus};
use super::*;
use gpui_kit::base::Selectable;
use multi_launcher::launcher::jump_mode::TargetKind;
type Draft = Option<std::rc::Rc<std::cell::RefCell<JumpGeometryDraft>>>;
use gpui_kit::component::{ActiveTheme as _, Sizable as _};
use multi_launcher::regex_tester::{
    RegexTestCase, RegexTestCaseCollectionError, RegexTestCaseExpectation, RegexTestCaseId,
    RegexTestCaseStatus, RegexTestCases,
};
use std::time::Instant;

pub(super) struct CaseEditor {
    pub(super) label: Entity<InputState>,
    pub(super) input: Entity<TextareaState>,
    focus: FocusHandle,
    _subscriptions: Vec<Subscription>,
}
impl CaseEditor {
    fn new(
        case: &RegexTestCase,
        receipt: utility_mount::MountReceipt,
        case_receipt: utility_mount::MountReceipt,
        window: &mut Window,
        cx: &mut Context<RegexWorkspace>,
    ) -> Self {
        let id = case.id;
        let label = cx.new(|cx| InputState::new(window, cx).placeholder("Optional case label"));
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 4)
                .placeholder("Case input")
        });
        label.update(cx, |input, cx| {
            input.set_value(case.label.clone().unwrap_or_default(), window, cx)
        });
        input.update(cx, |input, cx| {
            input.set_value(case.input.clone(), window, cx)
        });
        let label_receipt = receipt.clone();
        let label_case_receipt = case_receipt.clone();
        let label_sub = cx.subscribe(
            &label,
            move |view: &mut RegexWorkspace, input: Entity<InputState>, event: &InputEvent, cx| {
                if !case_live(view, &label_receipt, &label_case_receipt, id)
                    || !matches!(event, InputEvent::Change)
                {
                    return;
                }
                let value = input.read(cx).value().to_string();
                let value = (!value.is_empty()).then_some(value);
                if let Some(case) = view.session.draft.test_cases.get_mut(id) {
                    if case.label != value {
                        case.label = value;
                        case_changed(view, cx);
                    }
                }
            },
        );
        let label_focus = observe_editor_focus(
            &label.focus_handle(cx),
            EditorFocus::CaseLabel(id),
            &receipt,
            window,
            cx,
        );
        let input_focus = observe_editor_focus(
            &input.focus_handle(cx),
            EditorFocus::CaseText(id),
            &receipt,
            window,
            cx,
        );
        let input_sub = cx.subscribe(
            &input,
            move |view: &mut RegexWorkspace,
                  input: Entity<TextareaState>,
                  event: &InputEvent,
                  cx| {
                if !case_live(view, &receipt, &case_receipt, id)
                    || !matches!(event, InputEvent::Change)
                {
                    return;
                }
                let value = input.read(cx).value().to_string();
                if let Some(case) = view.session.draft.test_cases.get_mut(id) {
                    if case.input != value {
                        case.input = value;
                        case_changed(view, cx);
                    }
                }
            },
        );
        Self {
            label,
            input,
            focus: cx.focus_handle(),
            _subscriptions: vec![label_sub, input_sub, label_focus, input_focus],
        }
    }
}
fn case_live(
    view: &RegexWorkspace,
    receipt: &utility_mount::MountReceipt,
    case_receipt: &utility_mount::MountReceipt,
    id: RegexTestCaseId,
) -> bool {
    receipt.is_current()
        && case_receipt.is_current()
        && receipt.matches(&view.mount.receipt)
        && case_receipt.matches(&view.mount.case_receipt)
        && view.cases_expanded
        && !view.presets.has_confirmation()
        && view.showing(Section::TestCases)
        && view.open
        && !view.rehosting
        && !view.admission.is_fenced()
        && view.session.draft.test_cases.get(id).is_some()
}
fn case_changed(view: &mut RegexWorkspace, cx: &mut Context<RegexWorkspace>) {
    view.clipboard_epochs.cases.fetch_add(1, Ordering::AcqRel);
    view.session.mark_test_cases_changed(Instant::now());
    view.cases_error = None;
    view.pump(cx);
    cx.notify();
}
pub(super) fn editor_focused(view: &RegexWorkspace, window: &Window, cx: &App) -> bool {
    view.showing(Section::TestCases)
        && view.cases_expanded
        && view.mount.cases.values().any(|editor| {
            editor.label.focus_handle(cx).is_focused(window)
                || editor.input.focus_handle(cx).is_focused(window)
        })
}
pub(super) fn sync_editors(
    view: &mut RegexWorkspace,
    window: &mut Window,
    cx: &mut Context<RegexWorkspace>,
) {
    let ids: HashSet<_> = view
        .session
        .draft
        .test_cases
        .iter()
        .map(|case| case.id)
        .collect();
    view.mount.cases.retain(|id, _| ids.contains(id));
    let missing: Vec<_> = view
        .session
        .draft
        .test_cases
        .iter()
        .filter(|case| !view.mount.cases.contains_key(&case.id))
        .cloned()
        .collect();
    for case in missing {
        let editor = CaseEditor::new(
            &case,
            view.mount.receipt.clone(),
            view.mount.case_receipt.clone(),
            window,
            cx,
        );
        view.mount.cases.insert(case.id, editor);
    }
}
fn failure_detail(expected: RegexTestCaseExpectation) -> &'static str {
    match expected {
        RegexTestCaseExpectation::Match => "Expected a substring match, but none was found.",
        RegexTestCaseExpectation::NoMatch => {
            "Expected no match, but the pattern matched part of the input."
        }
    }
}

fn status_text(status: Option<&RegexTestCaseStatus>) -> String {
    match status {
        None | Some(RegexTestCaseStatus::Pending) => "Pending".into(),
        Some(RegexTestCaseStatus::Pass) => "Pass".into(),
        Some(RegexTestCaseStatus::Fail) => "Fail".into(),
        Some(RegexTestCaseStatus::PatternError(error)) => {
            format!("Invalid pattern: {}", error.message)
        }
        Some(RegexTestCaseStatus::Unevaluated(reason)) => {
            format!("Not evaluated: {}", super::regex_tester::suspension(reason))
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct JumpScope {
    generation: u64,
    information: u64,
    revision: u64,
    epoch: u64,
    count: usize,
    expanded: bool,
    at_limit: bool,
    copying: bool,
}
impl JumpScope {
    pub fn new(view: &RegexWorkspace) -> Self {
        let cases = &view.session.draft.test_cases;
        Self {
            generation: view.mount.case_receipt.generation(),
            information: view.information_generation,
            revision: view.session.test_case_revision(),
            epoch: view.clipboard_epochs.cases.load(Ordering::Acquire),
            count: cases.len(),
            expanded: view.cases_expanded,
            at_limit: cases.len() >= view.session.test_case_policy().maximum_cases,
            copying: view.clipboard_pending,
        }
    }
    fn current(self, view: &RegexWorkspace, window: &mut Window, cx: &mut App) -> bool {
        self == Self::new(view)
            && view.mount.case_receipt.is_current()
            && view.showing(Section::TestCases)
            && !view.presets.has_confirmation()
            && view.is_mounted_in(window.window_handle().window_id(), view.popout)
            && !view.rehosting
            && !view.admission.is_fenced()
            && window.is_window_active()
            && !window.has_active_dialog(cx)
            && !window.has_active_prompt()
    }
    pub fn allows(self, target: Target) -> bool {
        match target {
            Target::Disclosure => true,
            Target::Add => !self.at_limit,
            Target::Run => self.count != 0,
            Target::Summary => !self.copying,
            Target::Row(row, action) => {
                self.contains(row)
                    && match action {
                        CaseAction::Up => row.index > 0,
                        CaseAction::Down => row.index + 1 < self.count,
                        _ => true,
                    }
            }
        }
    }
    pub fn contains(self, row: Row) -> bool {
        self.expanded && row.generation == self.generation && row.index < self.count
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct Row {
    generation: u64,
    id: RegexTestCaseId,
    index: usize,
}
impl Row {
    fn matches(self, cases: &RegexTestCases) -> bool {
        cases
            .as_slice()
            .get(self.index)
            .is_some_and(|case| case.id == self.id)
    }
    pub fn field_name(self, text: bool) -> String {
        format!(
            "case-field-{}-{}-{}",
            self.generation,
            self.id.value(),
            if text { "input" } else { "label" }
        )
    }
    pub fn field_order(self, text: bool) -> u64 {
        11 + self.index as u64 * 4 + u64::from(text) * 2
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Target {
    Disclosure,
    Add,
    Run,
    Summary,
    Row(Row, CaseAction),
}
impl Target {
    pub fn name(self) -> String {
        match self {
            Self::Row(row, action) => format!(
                "case-action-{}-{}-{}",
                row.generation,
                row.id.value(),
                action.token()
            ),
            _ => format!("cases-{self:?}"),
        }
    }
    pub fn metadata(self) -> (&'static str, TargetKind, u64) {
        match self {
            Self::Disclosure => ("Toggle test cases", TargetKind::Button, 10),
            Self::Add => ("Add test case", TargetKind::Button, 12),
            Self::Run => ("Run test cases", TargetKind::Button, 14),
            Self::Summary => ("Copy test summary", TargetKind::Button, 16),
            Self::Row(row, action) => {
                let (label, kind, offset) = match action {
                    CaseAction::Up => ("Move test case up", TargetKind::Button, 0),
                    CaseAction::Down => ("Move test case down", TargetKind::Button, 1),
                    CaseAction::Duplicate => ("Duplicate test case", TargetKind::Button, 2),
                    CaseAction::Remove => ("Remove test case", TargetKind::Button, 3),
                    CaseAction::Match => ("Expect a match", TargetKind::Selectable, 4),
                    CaseAction::NoMatch => ("Expect no match", TargetKind::Selectable, 5),
                };
                (label, kind, 18 + row.index as u64 * 12 + offset * 2)
            }
        }
    }
    pub fn retained(self, view: &RegexWorkspace) -> bool {
        match self {
            Self::Row(row, _) => {
                view.cases_expanded
                    && view.mount.case_receipt.generation() == row.generation
                    && view.mount.cases.contains_key(&row.id)
            }
            _ => true,
        }
    }
    pub fn current(self, view: &RegexWorkspace) -> bool {
        self.retained(view)
            && match self {
                Self::Row(row, _) => row.matches(&view.session.draft.test_cases),
                _ => true,
            }
    }
}

pub(super) fn field_focus(view: &RegexWorkspace, name: &str, cx: &App) -> Option<FocusHandle> {
    if !name.starts_with("case-field-")
        || !view.cases_expanded
        || !view.showing(Section::TestCases)
        || !view.mount.case_receipt.is_current()
    {
        return None;
    }
    for (index, case) in view.session.draft.test_cases.iter().enumerate() {
        let row = Row {
            id: case.id,
            index,
            generation: view.mount.case_receipt.generation(),
        };
        let Some(editor) = view.mount.cases.get(&case.id) else {
            continue;
        };
        if row.field_name(false) == name {
            return Some(editor.label.focus_handle(cx));
        }
        if row.field_name(true) == name {
            return Some(editor.input.focus_handle(cx));
        }
    }
    None
}

fn button(
    view: &RegexWorkspace,
    button: Button,
    target: Target,
    draft: Draft,
    cx: &App,
) -> AnyElement {
    let jump = &view.mount.jump;
    let button = button
        .small()
        .pl(px(4.))
        .when(jump.core.controller.enabled(), |button| {
            let metrics = appearance::current(cx).metrics;
            button
                .min_h(px(super::jump_mode::jump_badge_height(metrics)))
                .pr(px(super::jump_mode::jump_badge_width(2, metrics) + 4.))
        });
    jump.button(button, Control::Cases(target), draft, cx)
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum CaseAction {
    Duplicate,
    Remove,
    Up,
    Down,
    Match,
    NoMatch,
}
impl CaseAction {
    fn token(self) -> &'static str {
        match self {
            Self::Duplicate => "duplicate",
            Self::Remove => "remove",
            Self::Up => "up",
            Self::Down => "down",
            Self::Match => "match",
            Self::NoMatch => "no-match",
        }
    }
}
fn case_error(error: RegexTestCaseCollectionError) -> &'static str {
    match error {
        RegexTestCaseCollectionError::LimitReached => "The test case limit is 100 cases.",
        RegexTestCaseCollectionError::IdentifierSpaceExhausted => {
            "No more test case identifiers are available in this session."
        }
        RegexTestCaseCollectionError::DuplicateIdentifier => {
            "The case list contains a duplicate identifier."
        }
        RegexTestCaseCollectionError::MissingCase => "The selected case no longer exists.",
    }
}
fn apply_action(
    cases: &mut RegexTestCases,
    id: RegexTestCaseId,
    action: CaseAction,
) -> Result<bool, RegexTestCaseCollectionError> {
    let index = cases
        .as_slice()
        .iter()
        .position(|case| case.id == id)
        .ok_or(RegexTestCaseCollectionError::MissingCase)?;
    match action {
        CaseAction::Duplicate => cases.duplicate(id).map(|_| true),
        CaseAction::Remove => Ok(cases.remove(id).is_some()),
        CaseAction::Up | CaseAction::Down => {
            let target = if matches!(action, CaseAction::Up) {
                index.saturating_sub(1)
            } else {
                (index + 1).min(cases.len().saturating_sub(1))
            };
            if target == index {
                return Ok(false);
            }
            Ok(cases.move_to(id, target))
        }
        CaseAction::Match | CaseAction::NoMatch => {
            let case = cases
                .get_mut(id)
                .ok_or(RegexTestCaseCollectionError::MissingCase)?;
            let expected = if action == CaseAction::Match {
                RegexTestCaseExpectation::Match
            } else {
                RegexTestCaseExpectation::NoMatch
            };
            if case.expected == expected {
                return Ok(false);
            }
            case.expected = expected;
            Ok(true)
        }
    }
}
fn apply(
    view: &mut RegexWorkspace,
    receipt: &utility_mount::MountReceipt,
    case_receipt: &utility_mount::MountReceipt,
    id: RegexTestCaseId,
    action: CaseAction,
    window: &mut Window,
    cx: &mut Context<RegexWorkspace>,
) {
    if !case_live(view, receipt, case_receipt, id) {
        return;
    }
    let removing_focused = matches!(action, CaseAction::Remove)
        && view.mount.cases.get(&id).is_some_and(|editor| {
            editor.focus.is_focused(window) || editor.focus.contains_focused(window, cx)
        });
    match apply_action(&mut view.session.draft.test_cases, id, action) {
        Ok(true) => {
            if removing_focused {
                view.focus_anchor(window, cx);
            }
            sync_editors(view, window, cx);
            case_changed(view, cx);
        }
        Ok(false) => {}
        Err(error) => {
            view.cases_error = Some(case_error(error).into());
            cx.notify();
        }
    }
}
#[inline(never)]
pub(super) fn render(
    view: &RegexWorkspace,
    draft: Draft,
    scroll: &ScrollHandle,
    cx: &mut Context<RegexWorkspace>,
) -> AnyElement {
    view.mount.jump.prune_cases(view);
    let receipt = view.mount.receipt.clone();
    let case_receipt = view.mount.case_receipt.clone();
    let enabled = view.open
        && !view.rehosting
        && !view.admission.is_fenced()
        && !view.presets.has_confirmation();
    let scope = JumpScope::new(view);
    let expanded = view.cases_expanded;
    let at_limit =
        view.session.draft.test_cases.len() >= view.session.test_case_policy().maximum_cases;
    let has_cases = !view.session.draft.test_cases.is_empty();
    let summary = view
        .session
        .test_case_summary()
        .copied()
        .unwrap_or_default();
    let toggle_receipt = receipt.clone();
    let add_receipt = receipt.clone();
    let run_receipt = receipt.clone();
    let copy_receipt = receipt.clone();
    let add_cases = case_receipt.clone();
    let run_cases = case_receipt.clone();
    let copy_cases = case_receipt.clone();
    let panel = div()
        .id("regex-test-cases")
        .flex()
        .flex_col()
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .gap_1()
        .child(
            div()
                .flex()
                .flex_shrink_0()
                .flex_wrap()
                .gap_1()
                .child(button(
                    view,
                    Button::new("regex-cases-disclosure")
                        .label(if expanded {
                            "▾ Test Cases"
                        } else {
                            "▸ Test Cases"
                        })
                        .disabled(!enabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !scope.current(view, window, cx) || !scope.allows(Target::Disclosure)
                            {
                                return;
                            }
                            if toggle_receipt.is_current()
                                && view.showing(Section::TestCases)
                                && view.open
                                && !view.rehosting
                                && !view.admission.is_fenced()
                            {
                                if editor_focused(view, window, cx) {
                                    view.mount
                                        .jump
                                        .control_focus(Control::Cases(Target::Disclosure), cx)
                                        .focus(window, cx);
                                }
                                view.cases_expanded = !view.cases_expanded;
                                cx.notify();
                            }
                        })),
                    Target::Disclosure,
                    draft.clone(),
                    cx,
                ))
                .child(button(
                    view,
                    Button::new("regex-cases-add")
                        .label("+ Add")
                        .disabled(!enabled || at_limit)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !scope.current(view, window, cx) || !scope.allows(Target::Add) {
                                return;
                            }
                            if !add_receipt.is_current()
                                || !add_cases.is_current()
                                || !view.showing(Section::TestCases)
                                || !view.open
                                || view.rehosting
                                || view.admission.is_fenced()
                            {
                                return;
                            }
                            match view.session.draft.test_cases.add(
                                None,
                                String::new(),
                                RegexTestCaseExpectation::Match,
                            ) {
                                Ok(_) => {
                                    sync_editors(view, window, cx);
                                    case_changed(view, cx);
                                }
                                Err(error) => {
                                    view.cases_error = Some(case_error(error).into());
                                    cx.notify();
                                }
                            }
                        })),
                    Target::Add,
                    draft.clone(),
                    cx,
                ))
                .child(button(
                    view,
                    Button::new("regex-cases-run")
                        .label(
                            if view.session.test_case_revision() == 0 || summary.pending > 0 {
                                "Run"
                            } else {
                                "Rerun"
                            },
                        )
                        .disabled(!enabled || !has_cases)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !scope.current(view, window, cx) || !scope.allows(Target::Run) {
                                return;
                            }
                            if run_receipt.is_current()
                                && run_cases.is_current()
                                && view.showing(Section::TestCases)
                                && view.open
                                && !view.rehosting
                                && !view.admission.is_fenced()
                                && !view.session.draft.test_cases.is_empty()
                            {
                                case_changed(view, cx);
                            }
                        })),
                    Target::Run,
                    draft.clone(),
                    cx,
                ))
                .child(button(
                    view,
                    Button::new("regex-cases-copy-summary")
                        .label("Copy summary")
                        .disabled(!enabled || view.clipboard_pending)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if !scope.current(view, window, cx) || !scope.allows(Target::Summary) {
                                return;
                            }
                            if copy_receipt.is_current()
                                && copy_cases.is_current()
                                && view.showing(Section::TestCases)
                            {
                                view.clipboard_action(
                                    super::regex_clipboard::Action::Cases,
                                    window,
                                    cx,
                                );
                            }
                        })),
                    Target::Summary,
                    draft.clone(),
                    cx,
                )),
        );
    let viewport = div()
        .id("regex-cases-scroll")
        .flex_1()
        .min_h(px(0.))
        .min_w(px(0.))
        .overflow_y_scroll()
        .track_scroll(scroll);
    let palette = appearance::current(cx).palette;
    let error = appearance::to_hsla(palette.error);
    let muted = cx.theme().muted_foreground;
    let mut body = div()
        .flex()
        .flex_col()
        .gap_1()
        .min_w(px(0.))
        .text_sm()
        .line_height(px(18.))
        .children(
            view.clipboard_feedback
                .as_ref()
                .map(|message| Label::new(message.clone()).id("regex-clipboard-feedback")),
        )
        .children(view.cases_error.as_ref().map(|message| {
            Label::new(message.clone())
                .id("regex-cases-error")
                .text_color(error)
        }));
    if !expanded {
        return panel.child(viewport.child(body)).into_any_element();
    }
    let cases = view.session.draft.test_cases.as_slice();
    let results = view.session.test_case_evaluation();
    body = body
        .child(
            Label::new(multi_launcher::regex_tester::clipboard_format::case_summary(summary))
                .id("regex-cases-summary")
                .text_color(muted),
        )
        .child(
            Label::new(
                "Match means any substring. Use ^…$ anchors to require a whole-input match.",
            )
            .id("regex-cases-help")
            .text_color(muted),
        );
    if let Some(multi_launcher::regex_tester::EvaluationResult::InvalidPattern(invalid)) =
        view.session.result()
    {
        body = body.child(
            Label::new(format!("Pattern error: {}", invalid.message))
                .id("regex-cases-pattern-error")
                .text_color(error),
        );
    }
    if cases.is_empty() {
        body = body.child(
            Label::new(
                "No test cases yet. Add one to check whether the pattern matches a sample input.",
            )
            .id("regex-cases-empty")
            .text_color(muted),
        );
    }
    for (index, case) in cases.iter().enumerate() {
        let Some(editor) = view.mount.cases.get(&case.id) else {
            continue;
        };
        let status = results
            .and_then(|result| result.results.iter().find(|item| item.case_id == case.id))
            .map(|item| &item.status);
        let id = case.id;
        let row = Row {
            id,
            index,
            generation: scope.generation,
        };
        let mut controls = div().flex().flex_wrap().gap_1();
        let mut expectations =
            div()
                .flex()
                .items_center()
                .flex_wrap()
                .gap_1()
                .child(Label::new("Expected:").id(SharedString::from(format!(
                    "regex-case-expected-{}",
                    id.value()
                ))));
        for (action, label) in [
            (CaseAction::Up, "↑"),
            (CaseAction::Down, "↓"),
            (CaseAction::Duplicate, "Duplicate"),
            (CaseAction::Remove, "Remove"),
            (CaseAction::Match, "Match"),
            (CaseAction::NoMatch, "No match"),
        ] {
            let captured = receipt.clone();
            let captured_case = case_receipt.clone();
            let target = Target::Row(row, action);
            let selected = matches!(
                (action, case.expected),
                (CaseAction::Match, RegexTestCaseExpectation::Match)
                    | (CaseAction::NoMatch, RegexTestCaseExpectation::NoMatch)
            );
            let item = Button::new(SharedString::from(format!(
                "regex-case-{}-{}",
                id.value(),
                action.token()
            )))
            .label(label)
            .selected(selected)
            .disabled(!enabled || !scope.allows(target))
            .on_click(cx.listener(move |view, _, window, cx| {
                if scope.current(view, window, cx) && scope.allows(target) && target.current(view) {
                    apply(view, &captured, &captured_case, id, action, window, cx);
                }
            }));
            let item = button(view, item, target, draft.clone(), cx);
            if matches!(action, CaseAction::Match | CaseAction::NoMatch) {
                expectations = expectations.child(item);
            } else {
                controls = controls.child(item);
            }
        }
        body = body.child(
            div()
                .id(SharedString::from(format!("regex-case-{}", id.value())))
                .track_focus(&editor.focus)
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    view.mount.jump.wrap(
                        Input::new(&editor.label)
                            .disabled(!enabled)
                            .aria_label("Test case label"),
                        Role::CaseField(row, false),
                        draft.clone(),
                        cx,
                    ),
                )
                .child(controls)
                .child(expectations)
                .child(
                    view.mount.jump.wrap(
                        Textarea::new(&editor.input)
                            .readonly(!enabled)
                            .aria_label("Test case input"),
                        Role::CaseField(row, true),
                        draft.clone(),
                        cx,
                    ),
                )
                .child(
                    Label::new(status_text(status))
                        .id(SharedString::from(format!(
                            "regex-case-status-{}",
                            id.value()
                        )))
                        .text_color(match status {
                            None | Some(RegexTestCaseStatus::Pending) => muted,
                            Some(RegexTestCaseStatus::Pass) => appearance::to_hsla(palette.success),
                            _ => error,
                        }),
                )
                .children(matches!(status, Some(RegexTestCaseStatus::Fail)).then(|| {
                    Label::new(failure_detail(case.expected))
                        .text_color(error)
                        .id(SharedString::from(format!(
                            "regex-case-failure-{}",
                            id.value()
                        )))
                })),
        );
    }
    panel.child(viewport.child(body)).into_any_element()
}
#[cfg(test)]
mod tests {
    use super::{CaseAction, apply_action, status_text};
    use multi_launcher::regex_tester::{
        RegexTestCaseExpectation, RegexTestCaseStatus, RegexTestCases,
    };
    #[test]
    fn case_jump_interleaves_forms_and_actions_and_retires_removed_or_replaced_fields() {
        use super::{JumpScope, Row, Target};
        let mut cases = RegexTestCases::default();
        let id = cases
            .add(None, "a42".into(), RegexTestCaseExpectation::Match)
            .unwrap();
        let second = cases.duplicate(id).unwrap();
        let row = Row {
            generation: 4,
            id,
            index: 0,
        };
        let next = Row {
            generation: 4,
            id: second,
            index: 1,
        };
        let scope = JumpScope {
            generation: 4,
            information: 1,
            revision: 2,
            epoch: 3,
            count: 2,
            expanded: true,
            at_limit: false,
            copying: false,
        };
        let orders = [
            Target::Disclosure.metadata().2,
            row.field_order(false),
            Target::Add.metadata().2,
            row.field_order(true),
            Target::Run.metadata().2,
            next.field_order(false),
            Target::Summary.metadata().2,
            next.field_order(true),
            Target::Row(row, CaseAction::Down).metadata().2,
            Target::Row(row, CaseAction::Duplicate).metadata().2,
            Target::Row(row, CaseAction::Remove).metadata().2,
            Target::Row(row, CaseAction::Match).metadata().2,
            Target::Row(row, CaseAction::NoMatch).metadata().2,
            Target::Row(next, CaseAction::Up).metadata().2,
        ];
        assert!(orders.windows(2).all(|pair| pair[0] < pair[1]));
        assert!(!scope.allows(Target::Row(row, CaseAction::Up)));
        assert!(!scope.allows(Target::Row(next, CaseAction::Down)));
        let collapsed = JumpScope {
            expanded: false,
            ..scope
        };
        assert!(!collapsed.contains(row) && collapsed.allows(Target::Run));
        assert!(!collapsed.allows(Target::Row(next, CaseAction::Duplicate)));
        assert!(
            !JumpScope {
                copying: true,
                ..scope
            }
            .allows(Target::Summary)
        );
        assert!(!JumpScope { count: 0, ..scope }.allows(Target::Run));
        assert!(
            !JumpScope {
                generation: 5,
                ..scope
            }
            .contains(row)
        );
        let replaced = Row {
            generation: 5,
            ..row
        };
        assert_ne!(row.field_name(true), replaced.field_name(true));
        assert_ne!(row.field_name(true), row.field_name(false));
        assert!(row.matches(&cases));
        assert!(apply_action(&mut cases, id, CaseAction::Down).unwrap());
        assert!(!row.matches(&cases));
        let moved = Row { index: 1, ..row };
        assert_eq!(moved.field_name(true), row.field_name(true));
        assert!(moved.matches(&cases));
        assert!(apply_action(&mut cases, id, CaseAction::Remove).unwrap());
        assert!(!moved.matches(&cases));
    }

    #[test]
    fn case_limit_disables_add_but_duplicate_reports_the_checked_collection_error() {
        use super::{JumpScope, RegexTestCaseCollectionError, Row, Target};
        use multi_launcher::regex_tester::policy::MAX_TEST_CASES;
        let mut cases = RegexTestCases::default();
        for _ in 0..MAX_TEST_CASES {
            cases
                .add(None, String::new(), RegexTestCaseExpectation::Match)
                .unwrap();
        }
        let row = Row {
            generation: 1,
            id: cases.as_slice()[0].id,
            index: 0,
        };
        let scope = JumpScope {
            generation: 1,
            information: 0,
            revision: 1,
            epoch: 1,
            count: cases.len(),
            expanded: true,
            at_limit: true,
            copying: false,
        };
        assert!(!scope.allows(Target::Add));
        assert!(scope.allows(Target::Row(row, CaseAction::Duplicate)));
        assert_eq!(
            apply_action(&mut cases, row.id, CaseAction::Duplicate),
            Err(RegexTestCaseCollectionError::LimitReached)
        );
        assert_eq!(cases.len(), MAX_TEST_CASES);
    }

    #[test]
    fn case_actions_preserve_exact_ids_and_reject_removed_case() {
        assert_ne!(CaseAction::Match.token(), CaseAction::NoMatch.token());
        let mut cases = RegexTestCases::default();
        let first = cases
            .add(None, "a".into(), RegexTestCaseExpectation::Match)
            .unwrap();
        assert!(apply_action(&mut cases, first, CaseAction::Duplicate).unwrap());
        let second = cases.as_slice()[1].id;
        assert_ne!(first, second);
        assert!(apply_action(&mut cases, second, CaseAction::Up).unwrap());
        assert_eq!(cases.as_slice()[0].id, second);
        assert!(apply_action(&mut cases, first, CaseAction::NoMatch).unwrap());
        assert!(!apply_action(&mut cases, first, CaseAction::NoMatch).unwrap());
        assert_eq!(
            cases.get(first).unwrap().expected,
            RegexTestCaseExpectation::NoMatch
        );
        assert!(apply_action(&mut cases, first, CaseAction::Remove).unwrap());
        assert!(apply_action(&mut cases, first, CaseAction::Duplicate).is_err());
        assert_eq!(cases.as_slice()[0].id, second);
    }
    #[test]
    fn case_status_does_not_confuse_pending_and_failure() {
        assert_eq!(status_text(None), "Pending");
        assert_eq!(status_text(Some(&RegexTestCaseStatus::Pass)), "Pass");
        assert_eq!(status_text(Some(&RegexTestCaseStatus::Fail)), "Fail");
        assert!(super::failure_detail(RegexTestCaseExpectation::Match).contains("none was found"));
        assert!(super::failure_detail(RegexTestCaseExpectation::NoMatch).contains("matched part"));
    }
}
