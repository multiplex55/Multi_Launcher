//! Explicit protected clipboard actions for the retained Regex workspace.
use super::regex_tester::{RegexWorkspace, Section};
use super::*;
use gpui_kit::component::{ActiveTheme, Sizable as _};
use multi_launcher::regex_tester::{CaptureValue, MatchCompleteness, EvaluationResult, SubstitutionEvaluationResult};

#[derive(Clone, Copy, Debug)]
pub(super) enum Action {
    Import,
    Pattern,
    Match,
    Capture,
    Preview {
        revision: u64,
        matched: multi_launcher::regex_tester::MatchId,
        group: Option<usize>,
        start: usize,
        end: usize,
    },
    All,
    Information,
    Replacement,
    ReplacementSelection { revision: u64, epoch: u64, start: usize, end: usize },
    Cases,
    Reference(&'static str),
}

#[derive(Default)]
pub(super) struct Epochs {
    pub source: Arc<AtomicU64>,
    pub pattern: Arc<AtomicU64>,
    pub matches: Arc<AtomicU64>,
    pub selection: Arc<AtomicU64>,
    pub capture: Arc<AtomicU64>,
    pub replacement: Arc<AtomicU64>,
    pub cases: Arc<AtomicU64>,
    pub reference: Arc<AtomicU64>,
}
impl Epochs {
    fn for_action(&self, action: Action) -> Arc<AtomicU64> {
        match action {
            Action::Import => self.source.clone(),
            Action::Pattern => self.pattern.clone(),
            Action::All => self.matches.clone(),
            Action::Match | Action::Information | Action::Preview { group: None, .. } => self.selection.clone(),
            Action::Capture | Action::Preview { group: Some(_), .. } => self.capture.clone(),
            Action::Replacement | Action::ReplacementSelection { .. } => self.replacement.clone(),
            Action::Cases => self.cases.clone(),
            Action::Reference(_) => self.reference.clone(),
        }
    }
    pub fn main_changed(&self, cases_changed: bool) {
        for epoch in [&self.matches, &self.selection, &self.capture, &self.replacement] {
            epoch.fetch_add(1, Ordering::AcqRel);
        }
        if cases_changed { self.cases.fetch_add(1, Ordering::AcqRel); }
    }
}

fn clear_wait(view: &mut RegexWorkspace, cx: &mut Context<RegexWorkspace>) {
    let _ = view.root.update(cx, |root, cx| {
        if root.restart_status.as_deref().is_some_and(|status| matches!(status,
            "Wait for the Regex Tester clipboard operation before restarting."
            | "Wait for the Regex Tester clipboard operation before quitting."
            | "Wait for the Regex Tester clipboard operation before closing.")) {
            root.restart_status = None;
            cx.notify();
        }
    });
}

fn available(session: &multi_launcher::regex_tester::RegexSession, capture: usize, action: Action) -> bool {
    let selected = session.selected_index().and_then(|index| session.matches().get(index));
    match action {
        Action::Import | Action::Pattern | Action::Cases | Action::Reference(_) => true,
        Action::Match | Action::Information => selected.is_some(),
        Action::Preview { .. } => preview_selection(session, capture, action).is_some(),
        Action::Capture => selected.and_then(|item| item.captures.get(capture))
            .is_some_and(|capture| matches!(&capture.value, CaptureValue::Matched { .. })),
        Action::All => !session.matches().is_empty(),
        Action::Replacement => session.substitution_enabled()
            && matches!(session.substitution_result(), Some(SubstitutionEvaluationResult::Success(_))),
        Action::ReplacementSelection { revision, start, end, .. } => {
            replacement_selection(session, revision, start, end).is_some()
        }
    }
}

fn replacement_selection(
    session: &multi_launcher::regex_tester::RegexSession, revision: u64, start: usize, end: usize,
) -> Option<&str> {
    if start >= end || !session.substitution_enabled() || session.revision() != revision
        || session.evaluated_revision() != Some(revision)
    { return None; }
    let Some(SubstitutionEvaluationResult::Success(result)) = session.substitution_result() else { return None; };
    super::regex_substitution::preview(&result.output).get(start..end)
}

fn preview_selection(
    session: &multi_launcher::regex_tester::RegexSession,
    capture: usize,
    action: Action,
) -> Option<&str> {
    let Action::Preview { revision, matched, group, start, end } = action else { return None };
    if start >= end || session.revision() != revision || session.evaluated_revision() != Some(revision) {
        return None;
    }
    let item = session.matches().get(session.selected_index()?)?;
    if item.id != matched { return None; }
    let text = match group {
        None => &item.text,
        Some(group) => {
            let current = item.captures.get(capture)?;
            if current.group_index != group { return None; }
            let CaptureValue::Matched { text, .. } = &current.value else { return None };
            text
        }
    };
    text.get(start..end)
}

fn payload(session: &multi_launcher::regex_tester::RegexSession, capture: usize, action: Action) -> Option<String> {
    let selected = session.selected_index().and_then(|index| session.matches().get(index));
    match action {
        Action::Import => None,
        Action::Reference(text) => Some(text.to_owned()),
        Action::Pattern => Some(session.draft.pattern.clone()),
        Action::Match => selected.map(|item| item.text.clone()),
        Action::Preview { .. } => preview_selection(session, capture, action).map(str::to_owned),
        Action::Capture => match &selected?.captures.get(capture)?.value {
            CaptureValue::Matched { text, .. } => Some(text.clone()),
            CaptureValue::Unmatched => None,
        },
        Action::All => (!session.matches().is_empty())
            .then(|| multi_launcher::regex_tester::clipboard_format::all_matches(session.matches())),
        Action::Information => selected.map(multi_launcher::regex_tester::clipboard_format::match_information),
        Action::Replacement => match session.substitution_result() {
            Some(SubstitutionEvaluationResult::Success(result)) if session.substitution_enabled() => Some(result.output.clone()),
            _ => None,
        },
        Action::ReplacementSelection { revision, start, end, .. } => {
            replacement_selection(session, revision, start, end).map(str::to_owned)
        }
        Action::Cases => Some(multi_launcher::regex_tester::clipboard_format::case_summary(
            session.test_case_summary().copied().unwrap_or_default()
        )),
    }
}

fn execute(
    backend: &dyn ClipboardBackend,
    text: Option<&str>,
    current: &dyn Fn() -> bool,
) -> Result<Option<String>, String> {
    if !current() {
        return Err("Clipboard request was superseded.".to_owned());
    }
    match text {
        Some(text) => match backend.write_text_if(text, current) {
            Ok(true) => Ok(None),
            Ok(false) => Err("Clipboard request was superseded.".to_owned()),
            Err(error) => Err(format!("Could not copy: {error}")),
        },
        None => backend.read_text().map(Some)
            .map_err(|error| format!("Could not read clipboard: {error}")),
    }
}

impl RegexWorkspace {
    pub(super) fn clipboard_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        if !self.open || self.rehosting || self.clipboard_pending || self.admission.is_fenced()
            || !self.mount.receipt.is_current() || !window.is_window_active()
            || window.window_handle().window_id() != self.mount.window.window_id()
        {
            return;
        }
        if let Action::ReplacementSelection { epoch, .. } = action
            && self.clipboard_epochs.replacement.load(Ordering::Acquire) != epoch
        { return; }
        let Some(native) = self.mount.native else { return; };
        if current_foreground_identity() != Some(native.identity) { return; }
        let text = payload(&self.session, self.selected_capture, action);
        if !matches!(action, Action::Import) && text.is_none() { return; }
        let Some(permit) = self.admission.admit() else { return; };
        self.clipboard_pending = true;
        self.clipboard_feedback = None;
        let epoch = self.clipboard_epochs.for_action(action);
        let publication_epoch = epoch.clone();
        let expected = epoch.load(Ordering::Acquire);
        let mount = self.mount.receipt.clone();
        let worker_mount = mount.clone();
        let host = self.mount.window;
        let visibility = self.visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let admission = self.admission.clone();
        let popout = self.popout;
        let task = cx.background_executor().spawn(async move {
            let current = || worker_mount.is_current() && epoch.load(Ordering::Acquire) == expected
                && !admission.is_fenced()
                && json_utility::native_host_current(&visibility, revision, Some(native), popout)
                && current_foreground_identity() == Some(native.identity);
            execute(&ArboardClipboardBackend, text.as_deref(), &current)
        });
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let result = task.await;
            let Some(view) = weak.upgrade() else { return; };
            let update = update_kit_window_content(host, &view, cx, |view, window, cx| {
                view.clipboard_pending = false;
                let current = view.open && mount.is_current()
                    && publication_epoch.load(Ordering::Acquire) == expected
                    && !view.admission.is_fenced()
                    && json_utility::native_host_current(&view.visibility, revision, Some(native), popout)
                    && current_foreground_identity() == Some(native.identity);
                if current {
                    match result {
                        Ok(Some(text)) => {
                            if text.len() > view.session.policy().text_bytes
                                && view.mount.text.focus_handle(cx).is_focused(window) {
                                view.focus_anchor(window, cx);
                            }
                            view.session.draft.test_text = text.clone();
                            view.clipboard_epochs.source.fetch_add(1, Ordering::AcqRel);
                            view.mount.text.update(cx, |input, cx| input.set_value(text, window, cx));
                            view.changed(false, cx);
                            view.clipboard_feedback = Some("Imported clipboard text.".into());
                        }
                        Ok(None) => view.clipboard_feedback = Some("Copied to clipboard.".into()),
                        Err(error) => view.clipboard_feedback = Some(error),
                    }
                }
                clear_wait(view, cx);
                cx.notify();
            });
            if update.is_err() {
                let _ = view.update(cx, |view, cx| {
                    view.clipboard_pending = false;
                    clear_wait(view, cx);
                    cx.notify();
                });
            }
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn replacement_selection_requires_current_utf8_result() {
        use super::replacement_selection;
        use multi_launcher::regex_tester::{RegexSession, session::EVALUATION_DEBOUNCE};
        use std::time::Instant;

        let now = Instant::now();
        let mut session = RegexSession::default();
        session.draft.pattern = ".".into();
        session.draft.test_text = "éabcdef".into();
        session.draft.replacement = "X".into();
        session.set_substitution_enabled(true, now);
        assert!(session.tick(now + EVALUATION_DEBOUNCE));
        let revision = session.revision();
        assert_eq!(replacement_selection(&session, revision, 0, 1), Some("X"));
        assert_eq!(replacement_selection(&session, revision, 1, 1), None);
        assert_eq!(replacement_selection(&session, revision.wrapping_add(1), 0, 1), None);
        session.draft.replacement = "é".into();
        session.mark_replacement_changed(now);
        assert_eq!(replacement_selection(&session, revision, 0, 1), None);
        assert!(session.tick(now + EVALUATION_DEBOUNCE));
        assert_eq!(replacement_selection(&session, revision, 0, 1), None);
        assert_eq!(replacement_selection(&session, revision, 0, 2), Some("é"));
        session.draft.replacement = "x".repeat(3_000);
        session.mark_replacement_changed(now);
        assert!(session.tick(now + EVALUATION_DEBOUNCE));
        let output = session.substitution_result().unwrap();
        let multi_launcher::regex_tester::SubstitutionEvaluationResult::Success(result) = output else {
            panic!("expected a truncated preview of a valid substitution");
        };
        let visible = super::super::regex_substitution::preview(&result.output).len();
        assert!(visible < result.output.len());
        assert!(replacement_selection(&session, revision, visible - 1, visible).is_some());
        assert!(replacement_selection(&session, revision, visible, visible + 1).is_none());
    }
    use super::{Action, Epochs, available, execute, payload};

    #[test]
    fn match_help_describes_only_the_values_available_to_copy() {
        assert_eq!(
            super::matches_help(0, false),
            "0 current values, joined with newlines; zero-width matches keep empty values."
        );
        assert_eq!(
            super::matches_help(17, true),
            "17 displayed values, joined with newlines; zero-width matches keep empty values."
        );
    }
    use multi_launcher::clipboard_modify::clipboard::{ClipboardBackend, ClipboardError};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    #[derive(Default)]
    struct CountingClipboard {
        reads: AtomicUsize,
        writes: AtomicUsize,
    }
    impl ClipboardBackend for CountingClipboard {
        fn read_text(&self) -> Result<String, ClipboardError> {
            self.reads.fetch_add(1, Ordering::SeqCst);
            Ok("clipboard sample".into())
        }
        fn write_text(&self, _: &str) -> Result<(), ClipboardError> {
            self.writes.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }
    #[test]
    fn clipboard_commands_follow_selection_pending_and_preview_without_implicit_effects() {
        use super::{Command, JumpScope};
        let mut session = multi_launcher::regex_tester::RegexSession::default();
        let epochs = Epochs::default();
        let clipboard = CountingClipboard::default();
        let now = Instant::now();
        session.draft.pattern = "(a)(b)?".into();
        session.draft.test_text = "a ab".into();
        session.draft.replacement = "$1".into();
        session.mark_changed(now);
        let snapshot = |session: &multi_launcher::regex_tester::RegexSession, capture, pending| {
            JumpScope::snapshot(session, capture, &epochs, 1, pending)
        };
        let initial = snapshot(&session, 1, false);
        assert!(initial.allows(Command::Import) && initial.allows(Command::Pattern));
        assert!(!initial.allows(Command::Match) && !initial.allows(Command::All));
        session.set_substitution_enabled(true, now);
        session.tick(now + Duration::from_millis(200));
        let first = snapshot(&session, 1, false);
        assert!(!first.allows(Command::Capture));
        assert!(first.allows(Command::Replacement));
        assert_ne!(first, snapshot(&session, 0, false));
        session.select_match(1);
        let second = snapshot(&session, 1, false);
        assert_ne!(first, second);
        let pending = snapshot(&session, 1, true);
        for (index, command) in Command::ALL.into_iter().enumerate() {
            assert_eq!(command as usize, index);
            assert!(second.allows(command));
            assert!(!pending.allows(command));
        }
        assert_eq!(Command::All.metadata(true).1, "Copy displayed matches");
        assert_eq!(Command::All.metadata(false).1, "Copy All Matches");
        let text = payload(&session, 1, Action::Capture).unwrap();
        assert_eq!(text, "b");
        assert!(execute(&clipboard, Some(&text), &|| first == second).is_err());
        assert_eq!(clipboard.reads.load(Ordering::Acquire), 0);
        assert_eq!(clipboard.writes.load(Ordering::Acquire), 0);
        execute(&clipboard, Some(&text), &|| second == snapshot(&session, 1, false)).unwrap();
        assert_eq!(clipboard.writes.load(Ordering::Acquire), 1);
        epochs.replacement.fetch_add(1, Ordering::AcqRel);
        assert_ne!(second, snapshot(&session, 1, false));
        session.set_substitution_enabled(false, now);
        assert!(!snapshot(&session, 1, false).allows(Command::Replacement));
    }

    #[test]
    fn explicit_effect_checks_authority_before_touching_clipboard() {
        let clipboard = CountingClipboard::default();
        assert!(execute(&clipboard, None, &|| false).is_err());
        assert!(execute(&clipboard, Some("sample"), &|| false).is_err());
        assert_eq!(clipboard.reads.load(Ordering::SeqCst), 0);
        assert_eq!(clipboard.writes.load(Ordering::SeqCst), 0);
        assert_eq!(execute(&clipboard, None, &|| true).unwrap().as_deref(), Some("clipboard sample"));
        assert_eq!(execute(&clipboard, Some(""), &|| true).unwrap(), None);
        assert_eq!(clipboard.reads.load(Ordering::SeqCst), 1);
        assert_eq!(clipboard.writes.load(Ordering::SeqCst), 1);
    }
    #[test]
    fn reference_copy_uses_exact_syntax_and_independent_authority() {
        use std::sync::atomic::Ordering;
        let epochs = super::Epochs::default();
        let reference = epochs.for_action(super::Action::Reference("\\p{Greek}"));
        let pattern = epochs.for_action(super::Action::Pattern);
        reference.fetch_add(1, Ordering::AcqRel);
        assert_eq!(pattern.load(Ordering::Acquire), 0);
        let session = multi_launcher::regex_tester::RegexSession::default();
        assert_eq!(super::payload(&session, 0, super::Action::Reference("\\p{Greek}")).as_deref(), Some("\\p{Greek}"));
    }

    #[test]
    fn preview_copy_requires_a_live_nonempty_utf8_selection_and_uses_detail_epochs() {
        let mut session = multi_launcher::regex_tester::RegexSession::default();
        session.draft.pattern = "x(é🦀z)(!)".into();
        session.draft.test_text = "xé🦀z! xé🦀z!".into();
        let now = Instant::now();
        session.mark_changed(now);
        assert!(session.tick(now + Duration::from_millis(200)));
        session.select_match(0);
        let revision = session.revision();
        let matched = session.matches()[0].id;
        let selection = |group, start, end| Action::Preview { revision, matched, group, start, end };
        let full = selection(None, 1, 7);
        let capture = selection(Some(1), 2, 6);
        assert_eq!(payload(&session, 0, full).as_deref(), Some("é🦀"));
        let text = payload(&session, 0, capture).unwrap();
        assert_eq!(text, "🦀");
        let clipboard = CountingClipboard::default();
        assert!(execute(&clipboard, Some(&text), &|| false).is_err());
        assert_eq!(clipboard.writes.load(Ordering::SeqCst), 0);
        assert_eq!(execute(&clipboard, Some(&text), &|| true).unwrap(), None);
        assert_eq!(clipboard.writes.load(Ordering::SeqCst), 1);
        assert_eq!(clipboard.reads.load(Ordering::SeqCst), 0);
        assert!(payload(&session, 1, capture).is_none());
        for (start, end) in [(0, 0), (7, 1), (2, 7), (1, 4), (0, usize::MAX)] {
            assert!(payload(&session, 0, selection(None, start, end)).is_none());
        }
        let epochs = Epochs::default();
        assert!(std::sync::Arc::ptr_eq(&epochs.for_action(full), &epochs.selection));
        assert!(std::sync::Arc::ptr_eq(&epochs.for_action(capture), &epochs.capture));
        session.select_match(1);
        assert!(payload(&session, 0, full).is_none());
        session.select_match(0);
        session.mark_changed(now);
        assert!(payload(&session, 0, capture).is_none());
        assert!(session.tick(now + Duration::from_millis(200)));
        assert!(payload(&session, 0, full).is_none());
    }

    #[test]
    fn copy_payload_distinguishes_empty_and_unmatched_captures() {
        let mut session = multi_launcher::regex_tester::RegexSession::default();
        session.draft.pattern = "(a)?(b*)".into();
        session.draft.test_text = "".into();
        let now = Instant::now();
        session.mark_changed(now);
        session.tick(now + Duration::from_millis(200));
        assert!(!available(&session, 0, Action::Capture));
        assert!(available(&session, 1, Action::Capture));
        assert_eq!(payload(&session, 1, Action::Capture).as_deref(), Some(""));
    }
    #[test]
    fn unrelated_authority_survives_and_case_settlement_retires_summary() {
        let epochs = Epochs::default();
        let summary = epochs.for_action(Action::Cases);
        let pattern = epochs.for_action(Action::Pattern);
        let expected_summary = summary.load(Ordering::Acquire);
        let expected_pattern = pattern.load(Ordering::Acquire);
        let mut session = multi_launcher::regex_tester::RegexSession::default();
        let now = Instant::now();
        session.draft.test_cases.add(None, "a".into(), multi_launcher::regex_tester::RegexTestCaseExpectation::Match).unwrap();
        session.mark_test_cases_changed(now);
        let (_, _, cases) = super::super::regex_tester::advance_due(&mut session, now + Duration::from_millis(200));
        assert!(cases);
        if cases { epochs.cases.fetch_add(1, Ordering::AcqRel); }
        assert_ne!(summary.load(Ordering::Acquire), expected_summary);
        assert_eq!(pattern.load(Ordering::Acquire), expected_pattern);
    }
}

/// Only the seven explicit Clipboard panel buttons participate in Jump.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Command {
    Import, Pattern, Match, Capture, All, Information, Replacement,
}
impl Command {
    const ALL: [Self; 7] = [
        Self::Import, Self::Pattern, Self::Match, Self::Capture, Self::All,
        Self::Information, Self::Replacement,
    ];

    pub fn metadata(self, truncated: bool) -> (&'static str, &'static str, Action) {
        match self {
            Self::Import => ("import", "Use Clipboard Text", Action::Import),
            Self::Pattern => ("pattern", "Copy Pattern", Action::Pattern),
            Self::Match => ("match", "Copy Selected Match", Action::Match),
            Self::Capture => ("capture", "Copy Selected Capture", Action::Capture),
            Self::All => ("all", if truncated { "Copy displayed matches" } else { "Copy All Matches" }, Action::All),
            Self::Information => ("info", "Copy Match Information", Action::Information),
            Self::Replacement => ("replacement", "Copy Replacement Result", Action::Replacement),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct JumpScope {
    generation: u64,
    revision: u64,
    selected: Option<multi_launcher::regex_tester::MatchId>,
    group: Option<usize>,
    capture: usize,
    pub truncated: bool,
    epochs: [u64; 6],
    enabled: [bool; Command::ALL.len()],
}

impl JumpScope {
    pub fn new(view: &RegexWorkspace) -> Self {
        Self::snapshot(&view.session, view.selected_capture, &view.clipboard_epochs,
            view.information_generation, view.clipboard_pending)
    }

    fn snapshot(session: &multi_launcher::regex_tester::RegexSession, capture: usize,
        epochs: &Epochs, generation: u64, pending: bool) -> Self {
        let truncated = matches!(session.result(), Some(EvaluationResult::Success {
            completeness: MatchCompleteness::Truncated { .. }, .. }));
        let selected = session.selected_index().and_then(|index| session.matches().get(index));
        Self {
            generation, revision: session.revision(), selected: selected.map(|item| item.id),
            group: selected.and_then(|item| item.captures.get(capture)).map(|item| item.group_index),
            capture, truncated,
            epochs: [&epochs.source, &epochs.pattern, &epochs.matches, &epochs.selection,
                &epochs.capture, &epochs.replacement].map(|epoch| epoch.load(Ordering::Acquire)),
            enabled: Command::ALL.map(|command| !pending && available(session, capture, command.metadata(truncated).2)),
        }
    }

    pub fn allows(self, command: Command) -> bool { self.enabled[command as usize] }
}

fn matches_help(count: usize, truncated: bool) -> String {
    let scope = if truncated { "displayed" } else { "current" };
    format!("{count} {scope} values, joined with newlines; zero-width matches keep empty values.")
}

pub(super) fn render(view: &mut RegexWorkspace,
    draft: Option<std::rc::Rc<std::cell::RefCell<JumpGeometryDraft>>>,
    cx: &mut Context<RegexWorkspace>) -> AnyElement {
    let enabled = view.open && !view.rehosting && !view.admission.is_fenced() && !view.presets.has_confirmation();
    let scope = JumpScope::new(view);
    let jump = &view.mount.jump;
    let muted = cx.theme().muted_foreground;
    let help = |id: &'static str, text: SharedString| {
        Label::new(text).id(id).text_sm().text_color(muted)
            .w_full().min_w(px(0.)).whitespace_normal()
    };
    let mut panel = div().id("regex-clipboard").flex().flex_col().items_start()
        .min_w(px(0.)).gap(px(2.))
        .child(help("regex-clipboard-access-help",
            "Clipboard access happens only when you press an action.".into()));
    for command in Command::ALL {
        let (key, label, action) = command.metadata(scope.truncated);
        let current = view.mount.receipt.clone();
        let button = Button::new(SharedString::from(format!("regex-clipboard-{key}")))
            .small()
            .when(jump.core.controller.enabled(), |button| {
                button.pr(px(super::jump_mode::jump_badge_width(1, appearance::current(cx).metrics) + 4.))
            })
            .label(label).disabled(!enabled || !scope.allows(command))
            .on_click(cx.listener(move |view, _, window, cx| {
                if current.is_current() && current.matches(&view.mount.receipt)
                    && view.showing(Section::Clipboard) && !view.presets.has_confirmation()
                    && !window.has_active_dialog(cx) && !window.has_active_prompt()
                    && scope.allows(command) && scope == JumpScope::new(view)
                {
                    view.clipboard_action(action, window, cx);
                }
            }));
        panel = panel.child(jump.button(button, super::regex_jump::Control::Clipboard(command),
            draft.clone(), cx));
        panel = match command {
            Command::Import => panel.child(help("regex-clipboard-import-help",
                "Replaces only input / test text; keeps pattern, flags and replacement.".into())),
            Command::Capture => panel.child(help("regex-clipboard-capture-help",
                "Choose the capture in Selected match.".into())),
            Command::All => panel.child(help("regex-clipboard-all-help",
                matches_help(view.session.matches().len(), scope.truncated).into())),
            Command::Replacement => panel.child(help("regex-clipboard-result-help",
                "Copies the complete current output, including content beyond the preview.".into())),
            Command::Pattern | Command::Match | Command::Information => panel,
        };
    }
    panel.into_any_element()
}
