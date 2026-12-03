//! Retained Regex Tester editor backed by the shared matching session.
use super::*;
use gpui_kit::base::Selectable;
use multi_launcher::regex_tester::{
    CaptureValue, EvaluationResult, MatchCompleteness, RegexSession,
};
use std::time::Instant;

mod diagnostic;
pub(super) mod floating;
mod transfer;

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
pub(super) struct RegexMount {
    pub(super) receipt: utility_mount::MountReceipt,
    pub(super) window: AnyWindowHandle,
    pub(super) native: Option<NativeWindow>,
    pub(super) pattern: Entity<InputState>,
    pub(super) text: Entity<TextareaState>,
    pub(super) replacement: Entity<TextareaState>,
    pub(super) preset_name: Entity<InputState>,
    pub(super) jump: super::regex_jump::RegexJump,
    pub(super) reference_filter: Entity<InputState>,
    pub(super) examples_filter: Entity<InputState>,
    pub(super) preset_confirmation_focus: FocusHandle,
    pub(super) outer_scroll: ScrollHandle,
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
    information_open: bool,
    mount_owner: utility_mount::MountOwner,
    pub(super) mount: RegexMount,
    transfer: Option<transfer::RegexTransfer>,
    editor_focus: EditorFocus,
    pub(super) cases_expanded: bool,
    pub(super) cases_error: Option<String>,
    return_focus: Option<FocusHandle>,
    generation: u64,
    pub(super) activation_revision: Arc<AtomicU64>,
    pumping: bool,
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
    cx.on_focus(focus, window, move |view, _, _| {
        if receipt.matches(&view.mount.receipt) && receipt.is_current() && !view.rehosting {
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
    ) -> Self {
        let receipt = owner.attach();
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
                && !view.presets.has_confirmation() && view.inspectors.is_reference() && matches!(event, InputEvent::Change) {
                let next = input.read(cx).value().to_string();
                if next != view.inspectors.reference_query { view.inspectors.revoke(&view.clipboard_epochs); view.inspectors.reference_query = next; cx.notify(); }
            }
        });
        let examples_receipt = receipt.clone();
        let examples_sub = cx.subscribe(&examples_filter, move |view: &mut RegexWorkspace, input: Entity<InputState>, event: &InputEvent, cx| {
            if examples_receipt.is_current() && view.open && !view.rehosting && !view.admission.is_fenced()
                && !view.presets.has_confirmation() && view.inspectors.is_examples() && matches!(event, InputEvent::Change) {
                let next = input.read(cx).value().to_string();
                if next != view.inspectors.examples_query { view.inspectors.examples_query = next; view.inspectors.revision = view.inspectors.revision.wrapping_add(1); cx.notify(); }
            }
        });
        let preset_name = cx.new(|cx| InputState::new(window, cx).placeholder("Preset name"));
        let preset_receipt = receipt.clone();
        let preset_sub = cx.subscribe(&preset_name, move |view: &mut RegexWorkspace, input: Entity<InputState>, event: &InputEvent, cx| {
            if preset_receipt.is_current() && view.open && !view.rehosting && !view.admission.is_fenced()
                && view.presets.can_edit_name() && matches!(event, InputEvent::Change) {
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
            if observer_receipt.is_current() && view.open && !view.rehosting && view.inspectors.is_syntax() && !view.presets.has_confirmation() {
                let editor = input.read(cx);
                if editor.value().as_ref() == view.session.draft.pattern.as_str() {
                    let selected = view.session.visualization().and_then(|result| result.tree()).and_then(|tree| tree.best_node_for_selection(editor.selected_range()));
                    if view.syntax.selected != selected { view.syntax.selected = selected; cx.notify(); }
                }
            }
        });
        let pattern_receipt = receipt.clone();
        let pattern_sub = cx.subscribe(
            &pattern,
            move |view: &mut RegexWorkspace, input: Entity<InputState>, event: &InputEvent, cx| {
                if pattern_receipt.is_current()
                    && view.open
                    && !view.rehosting
                    && !view.admission.is_fenced()
                    && matches!(event, InputEvent::Change)
                {
                    let next = input.read(cx).value().to_string();
                    if next != view.session.draft.pattern {
                        view.clipboard_epochs.pattern.fetch_add(1, Ordering::AcqRel);
                        view.session.draft.pattern = next;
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
        let jump = super::regex_jump::RegexJump::new(jump_controller, cx);
        let mut subscriptions = vec![pattern_sub, text_sub, replacement_sub, preset_sub, reference_sub, examples_sub, selection_observer, focus_sub];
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
            replacement,
            preset_name,
            jump,
            reference_filter,
            examples_filter,
            preset_confirmation_focus: cx.focus_handle(),
            outer_scroll: ScrollHandle::default(),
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
        let mount = RegexMount::new(window, cx, &mount_owner, host, native, jump_controller);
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
            information_open: true,
            mount_owner,
            mount,
            transfer: None,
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
        if self.restore_source_mount(host) {
            return;
        }
        let jump_controller = self.mount.jump.core.controller.fresh();
        let owner = utility_mount::MountOwner::default();
        let mount = RegexMount::new(window, cx, &owner, host, native, jump_controller);
        let pattern = self.session.draft.pattern.clone();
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
        if self.rehosting {
            self.focus.focus(window, cx);
        } else if self.presets.has_confirmation() {
            self.mount.preset_confirmation_focus.focus(window, cx);
        } else {
            self.restore_editor_focus(window, cx);
        }
    }
    fn restore_editor_focus(&self, window: &mut Window, cx: &mut Context<Self>) {
        let target = match self.editor_focus {
            EditorFocus::Pattern => Some(self.pattern.focus_handle(cx)),
            EditorFocus::Text if self.session.draft.test_text.len() <= self.session.policy().text_bytes =>
                Some(self.text.focus_handle(cx)),
            EditorFocus::Replacement if self.session.draft.replacement.len() <= self.session.policy().replacement_bytes =>
                Some(self.replacement.focus_handle(cx)),
            EditorFocus::PresetName if self.presets.can_edit_name() => Some(self.preset_name.focus_handle(cx)),
            EditorFocus::ReferenceFilter if self.inspectors.is_reference() => Some(self.reference_filter.focus_handle(cx)),
            EditorFocus::ExamplesFilter if self.inspectors.is_examples() => Some(self.examples_filter.focus_handle(cx)),
            EditorFocus::CaseLabel(id) if self.cases_expanded => self.cases.get(&id).map(|case| case.label.focus_handle(cx)),
            EditorFocus::CaseText(id) if self.cases_expanded => self.cases.get(&id).map(|case| case.input.focus_handle(cx)),
            _ => None,
        };
        target.unwrap_or_else(|| self.pattern.focus_handle(cx)).focus(window, cx);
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
        self.selected_capture = 0;
    }
    pub(super) fn select_exact_match(&mut self, revision: u64, id: multi_launcher::regex_tester::MatchId, cx: &mut Context<Self>) -> bool {
        if !self.open || self.rehosting || self.admission.is_fenced() || self.presets.has_confirmation() || self.session.evaluated_revision() != Some(revision) { return false; }
        let Some(index) = super::regex_jump::exact_match_index(&self.session, revision, id) else { return false; };
        self.selection_changed();
        self.session.select_match(index);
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
        if self.popout {
            self.render_body(window, cx)
        } else {
            div()
                .id("regex-attached-scroll")
                .size_full()
                .min_h(px(0.))
                .overflow_y_scroll()
                .track_scroll(&self.mount.outer_scroll)
                .child(self.render_body(window, cx))
                .into_any_element()
        }
    }
}

// Erase each control group before composing the workspace. Keeping Kit's
// typed builders in a single unoptimized frame exhausts the Windows UI stack.
impl RegexWorkspace {
    #[inline(never)]
    fn render_flags(&self, cx: &mut Context<Self>) -> AnyElement {
        let render_receipt = self.mount.receipt.clone();
        let flags = self.session.draft.flags;
        let mut flag_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(Label::new("Flags"));
        for (index, flag, label, selected) in [
            (0, "i", "i · case insensitive", flags.case_insensitive),
            (1, "m", "m · multi-line", flags.multi_line),
            (
                2,
                "s",
                "s · dot matches newline",
                flags.dot_matches_new_line,
            ),
            (3, "u", "u · Unicode", flags.unicode),
            (4, "x", "x · ignore whitespace", flags.ignore_whitespace),
        ] {
            let owner = cx.entity().downgrade();
            let receipt = render_receipt.clone();
            flag_row = flag_row.child(
                Checkbox::new(SharedString::from(format!("regex-flag-{index}")))
                    .checked(selected)
                    .disabled(self.rehosting || self.admission.is_fenced())
                    .accessibility_label(label)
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
            );
        }
        flag_row.into_any_element()
    }

    #[inline(never)]
    fn render_host_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let rehost_receipt = self.mount.receipt.clone();
        let close_receipt = self.mount.receipt.clone();
        div()
            .flex()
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
    fn render_info_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let info_receipt = self.mount.receipt.clone();
        let visualize_receipt = self.mount.receipt.clone();
        div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_2()
            .child(Label::new("Engine: Rust regex · all matches"))
            .child(
                Button::new("regex-information-toggle")
                    .label(if self.information_open {
                        "Hide info"
                    } else {
                        "Show info"
                    })
                    .disabled(self.rehosting || self.admission.is_fenced())
                    .on_click(cx.listener(move |view, _, _, cx| {
                        if info_receipt.is_current()
                            && view.open
                            && !view.rehosting
                            && !view.admission.is_fenced()
                            && !view.presets.has_confirmation()
                        {
                            view.information_open = !view.information_open;
                            cx.notify();
                        }
                    })),
            )
            .child(
                Button::new("regex-visualize")
                    .label("Visualize")
                    .disabled(
                        self.rehosting
                            || self.admission.is_fenced()
                            || self.presets.has_confirmation(),
                    )
                    .on_click(cx.listener(move |view, _, window, cx| {
                        if visualize_receipt.is_current()
                            && view.open
                            && !view.rehosting
                            && !view.admission.is_fenced()
                            && !view.presets.has_confirmation()
                        {
                            view.information_open = true;
                            view.inspectors.open_syntax(&view.clipboard_epochs);
                            super::regex_syntax::reconcile(view, cx);
                            let scroll = view.outer_scroll.clone();
                            window.defer(cx, move |_, _| {
                                let offset = scroll.offset();
                                scroll.set_offset(point(offset.x, -scroll.max_offset().y));
                            });
                            cx.notify();
                        }
                    })),
            )
            .into_any_element()
    }

    #[inline(never)]
    fn render_pattern(
        &self,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let pattern_geometry = self.mount.pattern_geometry.clone();
        let geometry_receipt = self.mount.receipt.clone();
        let geometry_host = self.mount.window;
        let geometry_scroll = self.mount.outer_scroll.clone();
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(Label::new("Pattern /"))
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
    fn render_editor(
        &self,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let viewport_height = self.mount.outer_scroll.bounds().size.height;
        let viewport_height = if viewport_height > px(0.) {
            viewport_height
        } else if self.popout {
            window.viewport_size().height
        } else {
            px(floating::DEFAULT_SIZE.height - 36.)
        };
        let editor_height = (viewport_height - px(222.)).max(px(120.));
        let editor = self.render_test_editor(jump_draft.clone(), editor_height, cx);
        let info = self
            .information_open
            .then(|| self.render_match_information(jump_draft, editor_height, cx));
        div()
            .flex()
            .gap_2()
            .min_w(px(0.))
            .child(editor)
            .children(info)
            .into_any_element()
    }

    #[inline(never)]
    fn render_test_editor(
        &self,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        editor_height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let clear_source_receipt = self.mount.receipt.clone();
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w(px(0.))
            .child(Label::new("Input / test text"))
            .when(
                self.session.draft.test_text.len() <= self.session.policy().text_bytes,
                |element| {
                    element.child(
                        self.mount.jump.wrap(
                            Textarea::new(&self.text)
                                .readonly(self.rehosting || self.admission.is_fenced())
                                .h(editor_height)
                                .aria_label("Test Text"),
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
                                Button::new("regex-test-text-clear")
                                    .label("Clear Test Text")
                                    .disabled(self.rehosting || self.admission.is_fenced())
                                    .on_click(cx.listener(move |view, _, window, cx| {
                                        if clear_source_receipt.is_current()
                                            && view.open
                                            && !view.rehosting
                                            && !view.admission.is_fenced()
                                        {
                                            view.session.draft.test_text.clear();
                                            view.focus_anchor(window, cx);
                                            view.clipboard_epochs
                                                .source
                                                .fetch_add(1, Ordering::AcqRel);
                                            view.mount.text.update(cx, |input, cx| {
                                                input.set_value("", window, cx)
                                            });
                                            view.changed(false, cx);
                                        }
                                    })),
                            ),
                    )
                },
            )
            .into_any_element()
    }

    #[inline(never)]
    fn render_match_information(
        &self,
        jump_draft: Option<Rc<RefCell<JumpGeometryDraft>>>,
        editor_height: Pixels,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let render_receipt = self.mount.receipt.clone();
        let revision = self.session.revision();
        let count = self.session.matches().len();
        let owner = cx.entity().downgrade();
        let rows_receipt = render_receipt.clone();
        let row_draft = jump_draft.clone();
        let rows = gpui_kit::uniform_list("regex-match-rows", count, move |range, _, app| {
            let Some(view) = owner.upgrade() else {
                return Vec::<AnyElement>::new();
            };
            let state = view.read(app);
            if !rows_receipt.is_current() || !state.open || state.session.revision() != revision {
                return Vec::new();
            }
            range
                .filter_map(|index| {
                    let item = state.session.matches().get(index)?;
                    let label = format!(
                        "{} · {}:{} · {}",
                        index + 1,
                        item.location.line,
                        item.location.column,
                        preview(&item.text)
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
        .h(px(192.0));
        let selected_match = self
            .session
            .selected_index()
            .and_then(|index| self.session.matches().get(index).map(|item| (index, item)));
        let details = selected_match.map(|(index, item)| {
            let mut rows = vec![(
                0usize,
                format!(
                    "Match {} · bytes {}..{}: {}",
                    index + 1,
                    item.span.start_byte(),
                    item.span.end_byte(),
                    preview(&item.text)
                ),
            )];
            rows.extend(item.captures.iter().map(|capture| {
                let value = match &capture.value {
                    CaptureValue::Unmatched => "(unmatched)".to_owned(),
                    CaptureValue::Matched { text, span } => format!(
                        "bytes {}..{}: {}",
                        span.start_byte(),
                        span.end_byte(),
                        preview(text)
                    ),
                };
                (
                    capture.group_index,
                    format!(
                        "Capture {}{}: {value}",
                        capture.group_index,
                        capture
                            .name
                            .as_ref()
                            .map(|name| format!(" ({name})"))
                            .unwrap_or_default()
                    ),
                )
            }));
            (index, rows)
        });
        div()
            .id("regex-match-information")
            .w(gpui::relative(0.32))
            .min_w(px(92.))
            .max_h(editor_height)
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new("Matches"))
            .child(div().flex_shrink_0().child(rows))
            .children(details.map(|(index, rows)| {
                let match_id = self.session.matches()[index].id;
                let receipt = render_receipt.clone();
                let owner = cx.entity().downgrade();
                let selected = self.selected_capture;
                div()
                    .id("regex-capture-details")
                    .max_h(px(220.0))
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .children(rows.into_iter().map(move |(group, text)| {
                        if group == 0 {
                            return Label::new(text)
                                .id(SharedString::from(format!(
                                    "regex-match-detail-{revision}-{index}"
                                )))
                                .into_any_element();
                        }
                        let owner = owner.clone();
                        let receipt = receipt.clone();
                        Button::new(SharedString::from(format!(
                            "regex-capture-{revision}-{index}-{group}"
                        )))
                        .label(text)
                        .selected(selected == group - 1)
                        .on_click(move |_, _, cx| {
                            let _ = owner.update(cx, |view, cx| {
                                if receipt.is_current()
                                    && view.open
                                    && !view.rehosting
                                    && !view.admission.is_fenced()
                                    && view.session.revision() == revision
                                    && view
                                        .session
                                        .selected_index()
                                        .and_then(|selected| view.session.matches().get(selected))
                                        .is_some_and(|item| {
                                            item.id == match_id
                                                && item.captures.get(group - 1).is_some_and(
                                                    |capture| capture.group_index == group,
                                                )
                                        })
                                {
                                    view.selected_capture = group - 1;
                                    view.clipboard_epochs.capture.fetch_add(1, Ordering::AcqRel);
                                    cx.notify();
                                }
                            });
                        })
                        .into_any_element()
                    }))
            }))
            .into_any_element()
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
        let status = match self.session.result() {
            None => "Evaluating…".to_owned(),
            Some(EvaluationResult::InvalidPattern(_)) => "Invalid pattern".to_owned(),
            Some(EvaluationResult::Suspended(reason)) => {
                format!("Evaluation suspended: {reason:?}")
            }
            Some(EvaluationResult::Success {
                matches,
                completeness,
            }) => match completeness {
                MatchCompleteness::Complete => format!("{} matches", matches.len()),
                MatchCompleteness::Truncated { reason, at_least } => format!(
                    "{} displayed matches; truncated ({reason:?}, at least {at_least})",
                    matches.len()
                ),
            },
        };
        div()
            .flex()
            .gap_2()
            .child(
                self.mount.jump.wrap(
                    Button::new("regex-previous")
                        .label("Previous")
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
                    Button::new("regex-next")
                        .label("Next")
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
            .child(div().id("regex-status").role(Role::Status).child(status))
            .into_any_element()
    }

    #[inline(never)]
    fn render_body(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let scope = super::regex_jump::Scope::new(self);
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
        let info_controls = self.render_info_controls(cx);
        let pattern = self.render_pattern(jump_draft.clone(), cx);
        let flags = self.render_flags(cx);
        let diagnostic = diagnostic::render(self);
        let editor = self.render_editor(jump_draft.clone(), window, cx);
        let navigation = self.render_navigation(jump_draft, cx);
        div()
            .id("regex-workspace")
            .key_context("RegexUtilityWindow")
            .track_focus(&self.focus)
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .capture_action(cx.listener(
                move |view, _: &gpui_kit::base::input::Escape, window, cx| {
                    let contexts = window.context_stack();
                    if escape_receipt.is_current()
                        && view.open
                        && view.focus.contains_focused(window, cx)
                        && !window.has_active_dialog(cx)
                        && !context_stack_has_primary(&contexts, "PopupMenu")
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
                    && !context_stack_has_primary(&contexts, "Dialog")
                    && !context_stack_has_primary(&contexts, "AlertDialog");
                if key_receipt.is_current()
                    && view.open
                    && !view.rehosting
                    && child_free
                    && view.contains_focus(window, cx)
                    && event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                    && view.presets.has_confirmation()
                {
                    view.focus_anchor(window, cx);
                    view.presets.cancel_confirmation();
                    cx.notify();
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
                    && !view.admission.is_fenced()
                    && !context_stack_has_primary(&contexts, "PopupMenu")
                    && !context_stack_has_primary(&contexts, "Dialog")
                    && !context_stack_has_primary(&contexts, "AlertDialog")
                    && !view.presets.has_confirmation()
                    && event.keystroke.key == "f3"
                    && !event.keystroke.modifiers.control
                    && !event.keystroke.modifiers.alt
                    && !event.keystroke.modifiers.platform
                    && view.focus.contains_focused(window, cx)
                    && !window.has_active_dialog(cx)
                {
                    view.navigate(event.keystroke.modifiers.shift, cx);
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
            .child(super::regex_substitution::render(self, cx))
            .child(super::regex_cases::render(self, cx))
            .child(super::regex_clipboard::render(self, cx))
            .child(super::regex_history::render(self, cx))
            .child(super::regex_presets::render(self, cx))
            .children(jump_publisher)
            .child(super::regex_inspectors::render(self, cx))
            .into_any_element()
    }
}

impl RootWindow {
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
    use super::{
        Modifiers, advance_due, pending_timer, preview, provider_is_current, standalone_close_key,
        timer_current,
    };
    use multi_launcher::plugin::Plugin;
    use multi_launcher::plugins::regex_tester::RegexTesterPlugin;
    use multi_launcher::regex_tester::{CaptureValue, EvaluationResult, RegexSession};
    use std::time::{Duration, Instant};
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
