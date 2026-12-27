//! Regex workspace Jump scope, with exact evaluated match targets.
use super::regex_tester::{Opening, RegexWorkspace, Section};
use super::*;
use multi_launcher::launcher::jump_mode::{SemanticTargetId, TargetId, TargetKind};
use multi_launcher::regex_tester::{CaptureValue, MatchId, RegexSession};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Details {
    information_generation: u64,
    matched: MatchId,
    capture: Option<(usize, bool)>,
}

fn details(session: &RegexSession, generation: u64, selected_capture: usize) -> Option<Details> {
    if session.evaluated_revision() != Some(session.revision()) {
        return None;
    }
    let matched = session.matches().get(session.selected_index()?)?;
    Some(Details {
        information_generation: generation,
        matched: matched.id,
        capture: matched.captures.get(selected_capture).map(|capture| {
            (capture.group_index, matches!(&capture.value, CaptureValue::Matched { .. }))
        }),
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Scope {
    revision: Option<u64>,
    count: usize,
    text: bool,
    section: Option<Section>,
    details: Option<Details>,
    cases: Option<regex_cases::JumpScope>,
    clear_pattern: Option<u64>,
    clear_text: Option<u64>,
    clipboard: Option<regex_clipboard::JumpScope>,
    substitution: Option<regex_substitution::JumpScope>,
    presets: Option<regex_presets::JumpScope>,
    history: Option<regex_history::JumpScope>,
    inspector: Option<u64>,
    syntax: Option<regex_syntax::JumpScope>,
    copying: bool,
    blocked: bool,
}
impl Scope {
    pub fn new(view: &RegexWorkspace, cx: &App) -> Self {
        let presets = regex_presets::JumpScope::new(view);
        Self {
            syntax: regex_syntax::JumpScope::new(view, cx),
            revision: view.session.evaluated_revision(),
            section: view.active_section(),
            details: if view.showing(Section::SelectedMatch) {
                details(&view.session, view.information_generation, view.selected_capture)
            } else { None },
            cases: view.showing(Section::TestCases).then(|| regex_cases::JumpScope::new(view)),
            clear_pattern: (view.session.draft.pattern.len() > view.session.policy().pattern_bytes)
                .then(|| view.clipboard_epochs.pattern.load(Ordering::Acquire)),
            clear_text: (view.session.draft.test_text.len() > view.session.policy().text_bytes)
                .then(|| view.clipboard_epochs.source.load(Ordering::Acquire)),
            clipboard: view.showing(Section::Clipboard).then(|| regex_clipboard::JumpScope::new(view)),
            substitution: view.showing(Section::Substitution).then(|| regex_substitution::JumpScope::new(view)),
            presets,
            history: view.showing(Section::History).then(|| regex_history::JumpScope::new(view)),
            inspector: matches!(view.active_section(), Some(Section::Reference | Section::Examples))
                .then_some(view.inspectors.revision),
            copying: (view.showing(Section::SelectedMatch) || view.showing(Section::Reference))
                && view.clipboard_pending,
            count: view.session.matches().len(),
            text: view.session.draft.test_text.len() <= view.session.policy().text_bytes,
            blocked: !view.open
                || view.rehosting
                || view.admission.is_fenced()
                || !view.mount.receipt.is_current()
                || (view.presets.has_confirmation() && presets.is_none()),
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum Control {
    Cases(regex_cases::Target),
    ClearPattern,
    ClearText,
    Clipboard(regex_clipboard::Command),
    Substitution,
    ClearReplacement,
    Preset(regex_presets::Action),
    HistoryReload,
    HistoryRetry,
    HistoryLoad(u64, usize),
    Append(&'static str, usize),
    CopySyntax(&'static str, usize),
    Load(&'static str, usize),
    Flag(usize),
    Toggle,
    Visualize,
    CopyMatch,
    MatchText,
    CaptureText,
    CopyCapture,
}
impl Control {
    fn name(self) -> String {
        match self {
            Self::Cases(target) => return target.name(),
            Self::ClearPattern => "clear-pattern",
            Self::ClearText => "clear-text",
            Self::Clipboard(command) => return format!("clipboard-{}", command.metadata(false).0),
            Self::Substitution => "substitution",
            Self::ClearReplacement => "clear-replacement",
            Self::Preset(action) => return format!("preset-{action:?}"),
            Self::HistoryReload => "history-reload",
            Self::HistoryRetry => "history-retry",
            Self::HistoryLoad(generation, index) => return format!("history-load-{generation}-{index}"),
            Self::Append(id, _) => return format!("append-{id}"),
            Self::CopySyntax(id, _) => return format!("copy-syntax-{id}"),
            Self::Load(id, _) => return format!("load-{id}"),
            Self::Flag(index) => return format!("flag-{index}"),
            Self::Toggle => "information-toggle",
            Self::Visualize => "visualize",
            Self::CopyMatch => "copy-match",
            Self::MatchText => "full-match-text",
            Self::CaptureText => "full-capture-text",
            Self::CopyCapture => "copy-capture",
        }.into()
    }
    fn is_inspector(self) -> bool {
        matches!(self, Self::Cases(_) | Self::Clipboard(_) | Self::Substitution | Self::ClearReplacement | Self::Preset(_) | Self::HistoryReload | Self::HistoryRetry | Self::HistoryLoad(..) | Self::Append(..) | Self::CopySyntax(..) | Self::Load(..))
    }
    fn is_detail(self) -> bool {
        matches!(self, Self::CopyMatch | Self::MatchText | Self::CaptureText | Self::CopyCapture)
    }
}
#[derive(Clone, Copy)]
pub(super) enum Role {
    Control(Control),
    CaseField(regex_cases::Row, bool),
    Replacement,
    PresetName,
    Pattern,
    Text,
    ReferenceSearch,
    ExamplesSearch,
    Category,
    Information,
    Capture,
    Previous,
    Next,
    Match(u64, MatchId),
}
impl Role {
    fn name(self) -> String {
        match self {
            Self::Control(control) => control.name(),
            Self::CaseField(row, text) => row.field_name(text),
            Self::Replacement => "replacement".into(),
            Self::PresetName => "preset-name".into(),
            Self::Pattern => "pattern".into(),
            Self::Text => "text".into(),
            Self::ReferenceSearch => "reference-search".into(),
            Self::ExamplesSearch => "examples-search".into(),
            Self::Category => "reference-category".into(),
            Self::Information => "information-section".into(),
            Self::Capture => "capture-group".into(),
            Self::Previous => "previous".into(),
            Self::Next => "next".into(),
            Self::Match(revision, id) => format!("match-{revision}-{}", id.index()),
        }
    }
    fn metadata(self) -> (&'static str, TargetKind, u64) {
        match self {
            // Stock interleaves two counters, flags/actions and form controls.
            Self::Control(Control::Flag(index)) => ("Regex flag", TargetKind::Checkbox, 2 * index as u64),
            Self::Control(Control::Toggle) => ("Toggle match information", TargetKind::Button, 1),
            Self::Control(Control::Visualize) => ("Visualize regex syntax", TargetKind::Button, 3),
            Self::Control(Control::Cases(target)) => target.metadata(),
            Self::CaseField(row, text) => (if text { "Test case input" } else { "Test case label" }, TargetKind::TextEntry, row.field_order(text)),
            Self::Control(Control::ClearPattern) => ("Clear pattern", TargetKind::Button, 0),
            Self::Control(Control::ClearText) => ("Clear Test Text", TargetKind::Button, 10),
            Self::Control(Control::Clipboard(command)) => (command.metadata(false).1, TargetKind::Button, 10 + command as u64),
            Self::Control(Control::Substitution) => ("Enable substitution preview", TargetKind::Checkbox, 10),
            Self::Control(Control::ClearReplacement) => ("Clear replacement", TargetKind::Button, 11),
            Self::Replacement => ("Replacement", TargetKind::TextEntry, 11),
            Self::PresetName => ("Preset name", TargetKind::TextEntry, 1),
            Self::Control(Control::Preset(action)) => action.metadata(),
            Self::Pattern => ("Pattern", TargetKind::TextEntry, 5),
            Self::Text => ("Test Text", TargetKind::TextEntry, 7),
            Self::Control(Control::HistoryReload) => ("Reload history", TargetKind::Button, 10),
            Self::Control(Control::HistoryRetry) => ("Retry history record", TargetKind::Button, 11),
            Self::Control(Control::HistoryLoad(_, index)) => ("Load history entry", TargetKind::Button, 12 + index as u64),
            Self::ReferenceSearch => ("Search reference", TargetKind::TextEntry, 10),
            Self::ExamplesSearch => ("Search examples", TargetKind::TextEntry, 10),
            Self::Category => ("Reference category", TargetKind::ComboBox, 11),
            Self::Control(Control::Append(_, index)) => ("Append syntax", TargetKind::Button, 12 + 2 * index as u64),
            Self::Control(Control::CopySyntax(_, index)) => ("Copy syntax", TargetKind::Button, 13 + 2 * index as u64),
            Self::Control(Control::Load(_, index)) => ("Load example", TargetKind::Button, 11 + index as u64),
            Self::Information => ("Information section", TargetKind::ComboBox, 9),
            Self::Control(Control::CopyMatch) => ("Copy match", TargetKind::Button, 10),
            Self::Control(Control::MatchText) => ("Full match text", TargetKind::Button, 11),
            Self::Capture => ("Capture group", TargetKind::ComboBox, 12),
            Self::Control(Control::CaptureText) => ("Full capture text", TargetKind::Button, 13),
            Self::Control(Control::CopyCapture) => ("Copy capture", TargetKind::Button, 14),
            Self::Previous => ("Previous match", TargetKind::Button, 15),
            Self::Next => ("Next match", TargetKind::Button, 16),
            Self::Match(_, id) => ("Regex match", TargetKind::Button, 100 + id.index() as u64),
        }
    }
    fn preset_order(self, count: usize) -> u64 {
        let order = self.metadata().2;
        // Stock uses three counters: preset controls, flags/navigation and form fields.
        match self {
            Self::Control(Control::Preset(regex_presets::Action::Row(..) | regex_presets::Action::Reload)) => order * 3,
            Self::Control(Control::Preset(regex_presets::Action::Review(..))) => order,
            Self::PresetName | Self::Control(Control::Preset(_)) => (order + count as u64) * 3,
            Self::Previous => 16,
            Self::Next => 17,
            _ => (order / 2) * 3 + 1 + order % 2,
        }
    }
    fn allowed(self, scope: Scope) -> bool {
        !scope.blocked
            && match self {
                Self::Control(Control::Preset(action)) => scope.presets.is_some_and(|lane| lane.allows(action)),
                _ if scope.presets.is_some_and(|lane| lane.review.is_some()) => false,
                Self::Control(Control::Clipboard(command)) => scope.clipboard.is_some_and(|panel| panel.allows(command)),
                Self::Control(Control::Substitution) => scope.substitution.is_some(),
                Self::Control(Control::ClearReplacement) => scope.substitution.is_some_and(|panel| panel.blocked),
                Self::Replacement => scope.substitution.is_some_and(|panel| !panel.blocked),
                Self::PresetName => scope.presets.is_some_and(regex_presets::JumpScope::editor),
                Self::Control(Control::Cases(target)) => scope.cases.is_some_and(|cases| cases.allows(target)),
                Self::CaseField(row, _) => scope.cases.is_some_and(|cases| cases.contains(row)),
                Self::Control(Control::ClearPattern) => scope.clear_pattern.is_some(),
                Self::Control(Control::ClearText) => scope.clear_text.is_some(),
                Self::Pattern => scope.clear_pattern.is_none(),
                Self::Text => scope.text,
                Self::Information => scope.section.is_some(),
                Self::Control(Control::Flag(_) | Control::Toggle | Control::Visualize) => true,
                Self::Control(Control::HistoryReload) => scope.history.is_some_and(|history| history.reload),
                Self::Control(Control::HistoryRetry) => scope.history.is_some_and(|history| history.retry),
                Self::Control(Control::HistoryLoad(generation, index)) => scope.history
                    .is_some_and(|history| history.generation == generation && index < history.count),
                Self::ReferenceSearch | Self::Category | Self::Control(Control::Append(..)) =>
                    scope.section == Some(Section::Reference),
                Self::Control(Control::CopySyntax(..)) => scope.section == Some(Section::Reference) && !scope.copying,
                Self::ExamplesSearch | Self::Control(Control::Load(..)) => scope.section == Some(Section::Examples),
                Self::Control(_) | Self::Capture if scope.section != Some(Section::SelectedMatch)
                    || scope.revision.is_none() => false,
                Self::Control(Control::CopyMatch) => scope.details.is_some() && !scope.copying,
                Self::Control(Control::MatchText) => scope.details.is_some(),
                Self::Capture => scope.details.is_some_and(|details| details.capture.is_some()),
                Self::Control(Control::CaptureText | Control::CopyCapture) => {
                    matches!(scope.details.and_then(|details| details.capture), Some((_, true)))
                        && (!scope.copying || matches!(self, Self::Control(Control::CaptureText)))
                }
                Self::Previous | Self::Next => scope.revision.is_some() && scope.count > 0,
                Self::Match(revision, _) => {
                    scope.section == Some(Section::Matches)
                        && scope.revision == Some(revision)
                        && scope.count > 0
                }
            }
    }
}
pub(super) fn exact_match_index(
    session: &multi_launcher::regex_tester::RegexSession,
    revision: u64,
    id: MatchId,
) -> Option<usize> {
    (session.evaluated_revision() == Some(revision))
        .then(|| session.matches().iter().position(|item| item.id == id))
        .flatten()
}
fn review_held_activation(held: bool, unmodified: bool, key: u16, review_focused: bool) -> bool {
    held && unmodified && review_focused && matches!(key, 0x0d | 0x20)
}
fn key_without_frame(controller: &mut JumpModeController, receipt: PhysicalKeydown, generation: u64) -> bool {
    if receipt.held {
        super::scoped_jump::consume_owned_held(controller, receipt)
    } else {
        controller.process_key_down(receipt, None, generation).consumed
    }
}
type RowKey = (u64, MatchId);
pub(super) struct RegexJump {
    pub core: super::scoped_jump::ScopedJump,
    scope: Option<Scope>,
    popup: Option<Opening>,
    pub previous: FocusHandle,
    pub next: FocusHandle,
    pub syntax: regex_syntax::JumpTargets,
    controls: RefCell<HashMap<String, (Control, FocusHandle)>>,
    rows: Rc<RefCell<HashMap<TargetId, (u64, MatchId, FocusHandle)>>>,
    focus: Rc<RefCell<HashMap<RowKey, FocusHandle>>>,
    rendered: Rc<RefCell<HashSet<RowKey>>>,
}
impl RegexJump {
    pub fn new(controller: JumpModeController, cx: &mut Context<RegexWorkspace>) -> Self {
        Self {
            core: super::scoped_jump::ScopedJump::new("regex-tester", controller),
            scope: None,
            popup: None,
            previous: cx.focus_handle(),
            next: cx.focus_handle(),
            syntax: Default::default(),
            controls: Default::default(),
            rows: Default::default(),
            focus: Default::default(),
            rendered: Default::default(),
        }
    }
    pub fn set_popup(&mut self, opening: Option<Opening>) {
        if self.popup != opening {
            self.popup = opening;
            self.core.controller.retire();
            *self.core.frame.borrow_mut() = None;
        }
    }
    pub fn prune_cases(&self, view: &RegexWorkspace) {
        self.controls.borrow_mut().retain(|_, (control, _)| match control {
            Control::Cases(target) => target.retained(view),
            _ => true,
        });
    }
    pub fn retiring_row_focus(&self, scope: Scope, window: &Window) -> bool {
        if scope.blocked { return false; }
        if let Some(presets) = scope.presets {
            return self.controls.borrow().values().any(|(control, focus)| {
                matches!(control, Control::Preset(action) if !presets.retains(*action)) && focus.is_focused(window)
            });
        }
        scope.history.is_some_and(|history| {
            self.scope.and_then(|prior| prior.history)
                .is_some_and(|prior| prior.generation != history.generation)
                && self.controls.borrow().values().any(|(control, focus)| {
                    history.retires(*control) && focus.is_focused(window)
                })
        })
    }
    pub fn begin(
        &mut self,
        scope: Scope,
        window: &Window,
    ) -> Option<Rc<RefCell<JumpGeometryDraft>>> {
        let rendered = self.rendered.borrow();
        self.focus
            .borrow_mut()
            .retain(|key, focus| rendered.contains(key) || focus.is_focused(window));
        drop(rendered);
        self.rendered.borrow_mut().clear();
        if self.scope != Some(scope) {
            if self.scope.and_then(|prior| prior.syntax).is_some_and(|prior| {
                scope.syntax.is_none_or(|next| !prior.same_editor(next))
            }) {
                self.syntax.clear();
            }
            if self.scope.is_none_or(|prior| prior.revision != scope.revision || prior.details != scope.details) {
                self.controls.borrow_mut().retain(|_, (control, _)| !control.is_detail());
            }
            if self.scope.is_none_or(|prior| prior.inspector != scope.inspector || prior.section != scope.section) {
                self.controls.borrow_mut().retain(|_, (control, _)| !control.is_inspector());
            }
            if let Some(history) = scope.history {
                self.controls.borrow_mut().retain(|_, (control, _)| !history.retires(*control));
            }
            if let Some(presets) = scope.presets {
                self.controls.borrow_mut().retain(|_, (control, _)| match control {
                    Control::Preset(action) => presets.retains(*action),
                    _ => true,
                });
            }
            self.scope = Some(scope);
            self.core.controller.retire();
            *self.core.frame.borrow_mut() = None;
            self.rows.borrow_mut().clear();
            self.focus
                .borrow_mut()
                .retain(|(revision, _), _| Some(*revision) == scope.revision);
        }
        if scope.blocked || self.popup.is_some() {
            None
        } else {
            self.core.begin()
        }
    }
    pub fn control_focus(&self, control: Control, app: &App) -> FocusHandle {
        self.controls.borrow_mut().entry(control.name()).and_modify(|entry| entry.0 = control).or_insert_with(|| (control, app.focus_handle())).1.clone()
    }
    pub fn compact_button(&self, id: &'static str, app: &App) -> Button {
        // Reserve space before hinting so opening Jump cannot reflow the rows.
        Button::new(id).when(self.core.controller.enabled(), |button| {
            let metrics = appearance::current(app).metrics;
            let symbols = if matches!(id, "regex-previous" | "regex-next") {
                match self.scope.and_then(|scope| scope.section) {
                    Some(Section::Syntax) => regex_syntax::badge_symbols(&self.core.controller),
                    // These lists can push navigation past the single-letter hints.
                    Some(Section::TestCases | Section::History | Section::Presets
                        | Section::Reference | Section::Examples) => 2,
                    _ => 1,
                }
            } else {
                1
            };
            button.pr(px(super::jump_mode::jump_badge_width(symbols, metrics) + 4.))
        })
    }
    pub fn button(
        &self,
        button: Button,
        control: Control,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        self.wrap(button.track_focus(&self.control_focus(control, app)), Role::Control(control), draft, app)
    }
    pub fn wrap<E: IntoElement>(
        &self,
        element: E,
        role: Role,
        draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        app: &App,
    ) -> AnyElement {
        let (mut label, kind, mut order) = role.metadata();
        if let Role::Control(Control::Clipboard(command)) = role
            && let Some(panel) = self.scope.and_then(|scope| scope.clipboard)
        {
            label = command.metadata(panel.truncated).1;
        }
        if let Some(scope) = self.scope {
            let pattern = u64::from(scope.clear_pattern.is_some()) * 2;
            let text = u64::from(scope.clear_text.is_some()) * 2;
            order = match role {
                Role::Control(Control::Flag(_) | Control::ClearText) => order + pattern,
                Role::Control(Control::Cases(_)) => order + pattern + text,
                Role::Text => order - pattern,
                Role::Information | Role::CaseField(..) => order - pattern - text,
                _ => order,
            };
        }
        if let Some(presets) = self.scope.and_then(|scope| scope.presets) {
            order = role.preset_order(presets.count);
        }
        if self.scope.is_some_and(|scope| matches!(scope.section, Some(Section::Syntax | Section::Reference | Section::Examples | Section::History | Section::Clipboard | Section::Substitution | Section::TestCases)))
            && matches!(role, Role::Previous | Role::Next)
        {
            order = if matches!(role, Role::Previous) { u64::MAX - 1 } else { u64::MAX };
        }
        let draft = draft.filter(|_| self.scope.is_some_and(|scope| role.allowed(scope)));
        if matches!(role, Role::Text) {
            self.core
                .wrap_filling(element, role.name(), label, kind, order, draft, app)
        } else {
            self.core
                .wrap(element, role.name(), label, kind, order, draft, app)
        }
    }
    pub fn row_focus(&self, revision: u64, id: MatchId, app: &App) -> FocusHandle {
        let key = (revision, id);
        self.rendered.borrow_mut().insert(key);
        let focus = self
            .focus
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| app.focus_handle())
            .clone();
        self.rows.borrow_mut().insert(
            self.core.id(Role::Match(revision, id).name()),
            (revision, id, focus.clone()),
        );
        focus
    }
    pub fn publish(
        &self,
        draft: Rc<RefCell<JumpGeometryDraft>>,
        mount: utility_mount::MountReceipt,
        host: WindowId,
        scope: Scope,
        cx: &mut Context<RegexWorkspace>,
    ) -> AnyElement {
        self.core
            .publish(draft, cx, move |view, frame, window, cx, changed| {
                if !mount.is_current()
                    || !mount.matches(&view.mount.receipt)
                    || host != window.window_handle().window_id()
                    || view.mount.jump.scope != Some(scope)
                    || view.selector_popup_open(cx).is_some()
                    || Scope::new(view, cx) != scope
                {
                    return;
                }
                view.mount.jump.syntax.retain_frame(frame);
                view.mount
                    .jump
                    .rows
                    .borrow_mut()
                    .retain(|id, _| frame.has_target(id));
                let rendered = view.mount.jump.rendered.borrow();
                view.mount
                    .jump
                    .focus
                    .borrow_mut()
                    .retain(|key, focus| rendered.contains(key) || focus.is_focused(window));
                drop(rendered);
                if scope.blocked || !view.contains_focus(window, cx) || !window.is_window_active() {
                    view.retire_jump(cx);
                    return;
                }
                let retired = view.mount.jump.core.controller.reconcile_frame(Some(frame));
                if retired
                    || (changed
                        && view.mount.jump.core.controller.is_active()
                        && frame.matches_active_session)
                {
                    cx.notify();
                }
            })
    }
}
impl RegexWorkspace {
    pub(super) fn retire_jump(&mut self, cx: &mut Context<Self>) {
        if self.mount.jump.core.controller.retire() {
            cx.notify();
        }
    }
    pub(super) fn handle_regex_jump(
        &mut self,
        receipt: PhysicalKeydown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.presets.has_confirmation() {
            if !self.open
                || self.rehosting
                || self.admission.is_fenced()
                || !self.mount.receipt.is_current()
                || self.mount.window.window_id() != window.window_handle().window_id()
                || !window.is_window_active()
                || !self.contains_focus(window, cx)
                || window.has_active_dialog(cx)
            {
                return false;
            }
            let focus = &self.mount.preset_confirmation_focus;
            let review_focused = focus.is_focused(window) || focus.contains_focused(window, cx);
            if review_held_activation(
                receipt.held,
                receipt.modifiers == Modifiers::default(),
                receipt.virtual_key,
                review_focused,
            ) {
                return true;
            }
            if !review_focused {
                self.retire_jump(cx);
                return super::scoped_jump::consume_owned_held(&mut self.mount.jump.core.controller, receipt);
            }
        }
        let live = Scope::new(self, cx);
        let popup = self.selector_popup_open(cx);
        self.mount.jump.set_popup(popup);
        if let Some(opening) = popup {
            return self.handle_selector_popup_jump(opening, receipt, window, cx);
        }
        if live.blocked
            || context_stack_has_primary(&window.context_stack(), "List")
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
            || !self.mount.receipt.is_current()
            || self.mount.window.window_id() != window.window_handle().window_id()
            || !self.contains_focus(window, cx)
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
        {
            self.retire_jump(cx);
            return false;
        }
        if (self.mount.jump.syntax.focused(window) || self.mount.jump.controls.borrow().values()
            .any(|(control, focus)| (control.is_inspector() || matches!(control, Control::ClearPattern | Control::ClearText)) && focus.is_focused(window)))
            && !self.mount.jump.core.controller.is_active()
            && receipt.modifiers == Modifiers::default()
            && matches!(receipt.virtual_key, 0x0d | 0x20)
        {
            // Let Kit activate the focused control once. An inspector action
            // can move focus to Pattern before the first repeat arrives.
            self.mount.jump.core.controller.held_owned_vkeys.insert(receipt.virtual_key);
            return receipt.held || self.mount.jump.scope != Some(live);
        }
        let activation_focused = (live.count > 0
            && (self.mount.jump.previous.is_focused(window) || self.mount.jump.next.is_focused(window)))
            || (Role::Category.allowed(live) && self.category_trigger().is_focused(window))
            || (Role::Capture.allowed(live) && self.capture_trigger_focused(window))
            || (Role::Information.allowed(live) && self.information_trigger().is_focused(window))
            || self.mount.jump.controls.borrow().values().any(|(_, focus)| focus.is_focused(window));
        let held_nav = review_held_activation(
                receipt.held,
                receipt.modifiers == Modifiers::default(),
                receipt.virtual_key,
                activation_focused,
            );
        if !self
            .mount
            .jump
            .core
            .controller
            .should_process_key_down(receipt)
        {
            return held_nav;
        }
        if self.mount.jump.scope != Some(live) {
            self.retire_jump(cx);
            *self.mount.jump.core.frame.borrow_mut() = None;
            // A fresh configured leader still belongs to Jump while geometry is retired.
            let core = &mut self.mount.jump.core;
            return key_without_frame(&mut core.controller, receipt, core.generation) || held_nav;
        }
        let slot = self.mount.jump.core.frame.clone();
        let frame = slot.borrow();
        let generation = self.mount.jump.core.generation;
        let retired = self
            .mount
            .jump
            .core
            .controller
            .reconcile_frame(frame.as_ref());
        let outcome =
            self.mount
                .jump
                .core
                .controller
                .process_key_down(receipt, frame.as_ref(), generation);
        if let Some(target) = outcome
            .selected_target
            .filter(|target| frame.as_ref().is_some_and(|frame| frame.has_target(target)))
        {
            match target.semantic() {
                SemanticTargetId::Named(name) if live.cases.is_some() && name.starts_with("case-field-") => {
                    if let Some(focus) = regex_cases::field_focus(self, name, cx) {
                        focus.focus(window, cx);
                    }
                }
                SemanticTargetId::Named(name) if name == "replacement" && Role::Replacement.allowed(live) => {
                    self.mount.replacement.focus_handle(cx).focus(window, cx)
                }
                SemanticTargetId::Named(name) if name == "preset-name" && Role::PresetName.allowed(live) => {
                    self.mount.preset_name.focus_handle(cx).focus(window, cx)
                }
                SemanticTargetId::Named(name) if name == "pattern" && Role::Pattern.allowed(live) => {
                    self.mount.pattern.focus_handle(cx).focus(window, cx)
                }
                SemanticTargetId::Named(name) if name == "text" && live.text => {
                    self.mount.text.focus_handle(cx).focus(window, cx)
                }
                SemanticTargetId::Named(name)
                    if name == "information-section" && live.section.is_some() =>
                {
                    self.information_trigger().focus(window, cx)
                }
                SemanticTargetId::Named(name) if name == "reference-search" && Role::ReferenceSearch.allowed(live) => {
                    self.mount.reference_filter.focus_handle(cx).focus(window, cx)
                }
                SemanticTargetId::Named(name) if name == "examples-search" && Role::ExamplesSearch.allowed(live) => {
                    self.mount.examples_filter.focus_handle(cx).focus(window, cx)
                }
                SemanticTargetId::Named(name) if name == "reference-category" && Role::Category.allowed(live) => {
                    self.category_trigger().focus(window, cx)
                }
                SemanticTargetId::Named(name) if name == "previous" && live.count > 0 => {
                    self.mount.jump.previous.focus(window, cx)
                }
                SemanticTargetId::Named(name) if name == "capture-group" && Role::Capture.allowed(live) => {
                    self.focus_capture_trigger(window, cx);
                }
                SemanticTargetId::Named(name) if name == "next" && live.count > 0 => {
                    self.mount.jump.next.focus(window, cx)
                }
                _ => {
                    let control = match target.semantic() {
                        SemanticTargetId::Named(name) => self.mount.jump.controls.borrow().get(name).cloned(),
                        _ => None,
                    };
                    let row = self.mount.jump.rows.borrow().get(&target).cloned();
                    if let Some((control, focus)) = control {
                        if Role::Control(control).allowed(live) && match control {
                            Control::Cases(target) => target.current(self),
                            Control::Preset(regex_presets::Action::Row(generation, index, id)) =>
                                self.select_saved_preset(generation, index, id, window, cx),
                            _ => true,
                        } {
                            focus.focus(window, cx);
                        }
                    } else if let Some(focus) = self.mount.jump.syntax.focus_for(&target, self, cx) {
                        focus.focus(window, cx);
                    } else if let Some((revision, id, focus)) = row {
                        if self.select_exact_match(revision, id, cx) {
                            focus.focus(window, cx);
                        }
                    }
                }
            }
        }
        if retired || outcome.repaint {
            cx.notify();
        }
        outcome.consumed || held_nav
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn stale_regex_frame_consumes_only_the_leader_and_owned_repeats_without_buffering() {
        use super::{JumpModeController, Modifiers, PhysicalKeydown, key_without_frame};
        use multi_launcher::settings::{HintAlphabet, JumpModeChord};
        let mut controller = JumpModeController::new(true, JumpModeChord::default(), HintAlphabet::default());
        let leader = PhysicalKeydown {
            hwnd: 1, virtual_key: 0x20, scan_code: 0, extended: false,
            modifiers: Modifiers { shift: true, ..Default::default() }, held: false,
        };
        assert!(key_without_frame(&mut controller, leader, 1));
        assert!(!controller.is_active());
        assert!(key_without_frame(&mut controller, PhysicalKeydown { held: true, ..leader }, 1));
        for virtual_key in [0x41, 0x20, 0x0d] {
            assert!(!key_without_frame(&mut controller, PhysicalKeydown {
                virtual_key, modifiers: Modifiers::default(), ..leader
            }, 1));
        }
    }

    #[test]
    fn substitution_and_clipboard_targets_follow_information_in_display_order() {
        use super::regex_clipboard::Command;
        let toggle = Role::Control(Control::Substitution);
        let clear = Role::Control(Control::ClearReplacement);
        assert!(Role::Information.metadata().2 < toggle.metadata().2);
        assert!(toggle.metadata().2 < Role::Replacement.metadata().2);
        assert_eq!(Role::Replacement.metadata().2, clear.metadata().2);
        assert_ne!(Role::Replacement.name(), clear.name());
        let mut previous = Role::Information.metadata().2;
        for command in [Command::Import, Command::Pattern, Command::Match, Command::Capture,
            Command::All, Command::Information, Command::Replacement] {
            let role = Role::Control(Control::Clipboard(command));
            assert!(previous < role.metadata().2);
            previous = role.metadata().2;
        }
    }

    #[test]
    fn preset_controls_interleave_three_stock_counters_only_in_presets() {
        use super::regex_presets::Action;
        use multi_launcher::regex_tester::PresetId;
        let first = PresetId::new(1).unwrap();
        let second = PresetId::new(2).unwrap();
        let preset = |action| Role::Control(Control::Preset(action));
        let flag = |index| Role::Control(Control::Flag(index));
        let order = [
            preset(Action::Reload), flag(0), Role::Control(Control::Toggle),
            preset(Action::Row(4, 0, first)), flag(1), Role::Control(Control::Visualize),
            preset(Action::Row(4, 1, second)), flag(2), Role::Pattern,
            Role::PresetName, flag(3), Role::Text, preset(Action::Sample), flag(4), Role::Information,
            preset(Action::Replacement), Role::Previous, Role::Next, preset(Action::Save),
            preset(Action::Load(first)), preset(Action::Rename(first)), preset(Action::Update(first)),
            preset(Action::Delete(first)),
        ];
        assert!(order.windows(2).all(|pair| pair[0].preset_order(2) < pair[1].preset_order(2)));
        assert_eq!(preset(Action::Review(4, 1, first, true)).preset_order(2), 0);
        assert_eq!(preset(Action::Review(4, 1, first, false)).preset_order(2), 1);
    }

    #[test]
    fn history_jump_requires_current_generation_and_visible_published_rows() {
        use super::*;
        use multi_launcher::launcher::jump_mode::TargetMetadata;
        let history = regex_history::JumpScope { generation: 5, count: 2, reload: true, retry: false };
        let scope = Scope {
            section: Some(Section::History), cases: None, clear_pattern: None, clear_text: None, clipboard: None, substitution: None, presets: None, history: Some(history), inspector: None, revision: None,
            count: 0, syntax: None, details: None, copying: false, text: true, blocked: false,
        };
        let load = |generation, index| Role::Control(Control::HistoryLoad(generation, index));
        assert!(Role::Control(Control::HistoryReload).allowed(scope));
        assert!(!Role::Control(Control::HistoryRetry).allowed(scope));
        assert!(load(5, 0).allowed(scope));
        assert!(!load(4, 0).allowed(scope));
        assert!(!load(5, 2).allowed(scope));
        assert_ne!(load(4, 0).name(), load(5, 0).name());
        assert!(Role::Control(Control::HistoryRetry).metadata().2 < load(5, 0).metadata().2);
        assert!(load(5, 0).metadata().2 < load(5, 1).metadata().2);
        let bounds = |y| Bounds::from_corners(point(px(0.), px(y)), point(px(180.), px(y + 32.)));
        for index in 0..2 {
            let role = load(5, index);
            let (label, kind, order) = role.metadata();
            let id = scoped_jump::target_id("regex-tester", 1, role.name());
            let metadata = TargetMetadata::new(id, label, kind, order);
            assert_eq!(jump_mode::clipped_jump_geometry(metadata, bounds(index as f32 * 40.), bounds(0.)).is_some(), index == 0);
        }
    }

    #[test]
    fn inspector_controls_follow_filtered_order_and_pending_copy_without_an_evaluation() {
        let reference = Scope {
            section: Some(Section::Reference), cases: None, clear_pattern: None, clear_text: None, clipboard: None, substitution: None, presets: None, history: None, inspector: Some(4), revision: None, count: 0,
            syntax: None, details: None, copying: false, text: true, blocked: false,
        };
        let append = Role::Control(Control::Append("digit", 0));
        let copy = Role::Control(Control::CopySyntax("digit", 0));
        let roles = [Role::Information, Role::ReferenceSearch, Role::Category, append, copy,
            Role::Control(Control::Append("word", 1))];
        assert!(roles.iter().all(|role| role.allowed(reference)));
        assert!(roles.windows(2).all(|pair| pair[0].metadata().2 < pair[1].metadata().2));
        assert_eq!(append.name(), Role::Control(Control::Append("digit", 3)).name());
        assert!(!copy.allowed(Scope { copying: true, ..reference }));
        assert!(!append.allowed(Scope { blocked: true, ..reference }));
        assert_ne!(reference, Scope { inspector: Some(5), ..reference });
        let examples = Scope { section: Some(Section::Examples), ..reference };
        assert!(!append.allowed(examples));
        let load = Role::Control(Control::Load("horizontal", 0));
        assert!(load.allowed(examples) && !load.allowed(reference));
        assert!(Role::ExamplesSearch.metadata().2 < load.metadata().2);
    }
    use super::{Control, Details, Role, Scope, Section, details, exact_match_index, review_held_activation};
    use multi_launcher::regex_tester::MatchId;
    #[test]
    fn review_blocks_only_held_unmodified_activation_in_its_focus_scope() {
        assert!(review_held_activation(true, true, 0x0d, true));
        assert!(review_held_activation(true, true, 0x20, true));
        assert!(!review_held_activation(false, true, 0x0d, true));
        assert!(!review_held_activation(true, true, 0x1b, true));
        assert!(!review_held_activation(true, false, 0x20, true));
        assert!(!review_held_activation(true, true, 0x20, false));
    }
    #[test]
    fn selected_match_hints_interleave_stock_flags_and_form_controls() {
        use Control::{CaptureText, CopyCapture, CopyMatch, Flag, MatchText, Toggle, Visualize};
        use Role::Control as Item;
        let ordered = [
            Item(Flag(0)), Item(Toggle), Item(Flag(1)), Item(Visualize),
            Item(Flag(2)), Role::Pattern, Item(Flag(3)), Role::Text, Item(Flag(4)),
            Role::Information, Item(CopyMatch), Item(MatchText), Role::Capture,
            Item(CaptureText), Item(CopyCapture), Role::Previous, Role::Next,
        ];
        let mut names = std::collections::HashSet::new();
        for (index, role) in ordered.into_iter().enumerate() {
            assert!(names.insert(role.name()));
            assert_eq!(role.metadata().2, index as u64);
        }
    }

    #[test]
    fn detail_hints_require_current_match_and_distinguish_empty_unmatched_and_pending_copy() {
        use multi_launcher::regex_tester::RegexSession;
        use std::time::{Duration, Instant};
        let mut session = RegexSession::default();
        session.draft.pattern = "(a)(x)?(b*)".into();
        session.draft.test_text = "a ax".into();
        let now = Instant::now();
        session.mark_changed(now);
        assert!(session.tick(now + Duration::from_millis(200)));
        session.select_match(0);
        let scope = Scope {
            revision: session.evaluated_revision(),
            count: 2,
            text: true,
            section: Some(Section::SelectedMatch),
            details: details(&session, 1, 1),
            cases: None, clear_pattern: None, clear_text: None, clipboard: None, substitution: None, presets: None, history: None,
            inspector: None,
            syntax: None,
            copying: false,
            blocked: false,
        };
        assert!(Role::Capture.allowed(scope));
        assert!(Role::Control(Control::CopyMatch).allowed(scope));
        assert!(!Role::Control(Control::CopyCapture).allowed(scope));
        assert!(!Role::Control(Control::CaptureText).allowed(scope));
        let empty = Scope { details: details(&session, 1, 2), ..scope };
        assert_ne!(scope, empty);
        assert!(Role::Control(Control::CopyCapture).allowed(empty));
        assert!(Role::Control(Control::CaptureText).allowed(empty));
        let pending = Scope { copying: true, ..empty };
        assert!(!Role::Control(Control::CopyMatch).allowed(pending));
        assert!(!Role::Control(Control::CopyCapture).allowed(pending));
        assert!(Role::Control(Control::CaptureText).allowed(pending));
        assert!(Role::Control(Control::MatchText).allowed(pending));
        assert_ne!(details(&session, 2, 1), scope.details);
        session.select_match(1);
        assert_ne!(details(&session, 1, 1), scope.details);
        session.mark_changed(now);
        assert!(details(&session, 1, 1).is_none());
        let idle = Scope { details: None, revision: None, count: 0, section: None, ..scope };
        for control in [Control::Flag(0), Control::Toggle, Control::Visualize] {
            assert!(Role::Control(control).allowed(idle));
            assert!(!Role::Control(control).allowed(Scope { blocked: true, ..idle }));
        }
        assert!(!Role::Control(Control::MatchText).allowed(idle));
    }

    #[test]
    fn replaced_evaluation_rejects_reused_match_id() {
        use multi_launcher::regex_tester::RegexSession;
        use std::time::{Duration, Instant};
        let mut session = RegexSession::default();
        let now = Instant::now();
        session.draft.pattern = "a".into();
        session.draft.test_text = "a".into();
        session.mark_changed(now);
        session.tick(now + Duration::from_millis(200));
        let old = session.evaluated_revision().unwrap();
        let id = session.matches()[0].id;
        assert_eq!(exact_match_index(&session, old, id), Some(0));
        session.draft.test_text = "aa".into();
        session.mark_changed(now + Duration::from_millis(300));
        assert_eq!(exact_match_index(&session, old, id), None);
        session.tick(now + Duration::from_millis(500));
        assert_eq!(session.matches()[0].id, id);
        assert_eq!(exact_match_index(&session, old, id), None);
        assert_eq!(
            exact_match_index(&session, session.evaluated_revision().unwrap(), id),
            Some(0)
        );
    }
    #[test]
    fn stale_and_reviewed_matches_are_not_eligible() {
        let live = Scope {
            revision: Some(7),
            section: Some(Section::Matches),
            details: None,
            cases: None, clear_pattern: None, clear_text: None, clipboard: None, substitution: None, presets: None, history: None,
            inspector: None,
            syntax: None,
            copying: false,
            count: 2,
            text: true,
            blocked: false,
        };
        assert!(Role::Match(7, MatchId::new(1)).allowed(live));
        let recovery = Scope { clear_pattern: Some(4), clear_text: Some(9), text: false, ..live };
        assert!(!Role::Pattern.allowed(recovery) && !Role::Text.allowed(recovery));
        for action in [Control::ClearPattern, Control::ClearText] {
            assert!(Role::Control(action).allowed(recovery));
            assert!(!Role::Control(action).allowed(live));
            assert!(!Role::Control(action).allowed(Scope { blocked: true, ..recovery }));
        }
        assert_ne!(recovery, Scope { clear_text: Some(10), ..recovery });
        assert!(!Role::Match(6, MatchId::new(1)).allowed(live));
        assert!(Role::Information.allowed(live));
        let details = Scope {
            section: Some(Section::SelectedMatch),
            ..live
        };
        assert!(!Role::Match(7, MatchId::new(1)).allowed(details));
        assert!(Role::Information.allowed(details));
        assert!(!Role::Capture.allowed(details));
        let capture = Scope { details: Some(Details {
            information_generation: 1,
            matched: MatchId::new(0),
            capture: Some((2, false)),
        }), ..details };
        assert!(Role::Capture.allowed(capture));
        assert!(!Role::Capture.allowed(Scope { blocked: true, ..capture }));
        assert!(!Role::Capture.allowed(Scope { revision: None, ..capture }));
        let hidden = Scope {
            section: None,
            ..live
        };
        assert!(!Role::Information.allowed(hidden));
        assert!(!Role::Match(7, MatchId::new(1)).allowed(hidden));
        assert!(Role::Next.allowed(hidden));
        let reviewed = Scope {
            blocked: true,
            ..live
        };
        assert!(!Role::Pattern.allowed(reviewed));
        assert!(!Role::Match(7, MatchId::new(1)).allowed(reviewed));
        assert!(!Role::Text.allowed(Scope {
            text: false,
            ..live
        }));
    }
}
