use super::*;
use gpui_kit::base::Selectable;
use gpui_kit::component::ActiveTheme as _;
use multi_launcher::paste_sequence::{
    HotkeyChord, MAX_SEQUENCE_DELAY_MS, MAX_STEPS_PER_SEQUENCE, PASTE_SEQUENCES_FILE, PlaybackMode,
    SequenceDraft, SequenceId, SequenceInvocationContext, SequenceSnapshot, SequenceStore, Step,
};

mod floating;
mod jump;
pub(super) mod named_run;
mod picker_view;
mod preview;
pub(super) mod runtime;
mod prompt_view;
mod source_picker;
mod transfer;
pub(super) use floating::{
    DEFAULT_SIZE, KEY as FLOATING_KEY, MAX_SIZE, MIN_SIZE, render_current_frame,
};

const PROVIDER: &str = "paste_sequence";
pub(super) const TOOL: &str = "paste-sequences";
pub(super) const WAIT: &str = "Wait for Paste Sequences to finish saving or moving.";

pub(super) fn capture_paste_open_invocation(
    source: ActivationSource, cached: Option<multi_launcher::active_window::ExternalForegroundWindow>,
) -> Result<SequenceInvocationContext, String> {
    multi_launcher::paste_sequence::capture_protected_sequence_invocation(source, true, cached)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::gpui_frontend) enum DashboardPasteState {
    Blocked,
    Reuse,
    Create,
}

#[derive(Clone, Copy)]
struct DashboardPasteViewState {
    open: bool,
    suspended: bool,
    blocked: bool,
}

impl DashboardPasteState {
    fn for_view(allowed: bool, popup: bool, view: Option<DashboardPasteViewState>) -> Self {
        if !allowed || view.is_some_and(|view| view.blocked) { return Self::Blocked; }
        if view.is_some_and(|view| view.open || view.suspended) { return Self::Reuse; }
        if popup { Self::Blocked } else { Self::Create }
    }
}

pub(super) fn opener(query: &str) -> Option<Action> {
    use multi_launcher::common::strip_prefix_ci;
    let query = query.trim();
    let rest = strip_prefix_ci(query, "paste")?;
    if !rest.is_empty()
        && !(rest.starts_with(char::is_whitespace)
            && (rest.trim().eq_ignore_ascii_case("open") || rest.trim().eq_ignore_ascii_case(":open")))
        && !rest.eq_ignore_ascii_case(":open")
    {
        return None;
    }
    Some(multi_launcher::plugins::paste_sequence::open_action())
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    capabilities: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    let effective = multi_launcher::common::query::split_action_filters(query).0;
    enabled.is_none_or(|plugins| plugins.contains(PROVIDER))
        && multi_launcher::settings::provider_search_capability_enabled(capabilities, PROVIDER)
        && (named_id(query, action).is_some() || (opener(&effective).as_ref() == Some(action)
        && matches!(
            parse_action(action),
            Ok(Command::PasteSequence(
                multi_launcher::commands::PasteSequenceCommand::Open
            ))
        )))
}

pub(super) fn named_id(query: &str, action: &Action) -> Option<SequenceId> {
    let query = query.trim();
    multi_launcher::common::strip_prefix_ci(query, "paste")?;
    if explicit_open_alias(query) || action.args.is_some() { return None; }
    let Ok(Command::PasteSequence(multi_launcher::commands::PasteSequenceCommand::Run(id))) = parse_action(action) else { return None; };
    (action.action == format!("paste:run:{}", id.get())).then_some(id)
}

pub(super) fn explicit_open_alias(query: &str) -> bool {
    !query.trim().eq_ignore_ascii_case("paste") && opener(query).is_some()
}

pub(super) struct OpenPlugin;
impl multi_launcher::plugin::Plugin for OpenPlugin {
    fn name(&self) -> &str {
        PROVIDER
    }
    fn description(&self) -> &str {
        "Create and manage paste sequences"
    }
    fn capabilities(&self) -> &[&str] {
        &["search"]
    }
    fn query_prefixes(&self) -> &[&str] {
        &["paste", "paste:open"]
    }
    fn search(&self, query: &str) -> Vec<Action> {
        opener(query).into_iter().collect()
    }
    fn commands(&self) -> Vec<Action> {
        vec![Action {
            label: "paste".into(),
            desc: "Paste Sequences".into(),
            action: "query:paste".into(),
            args: None,
        }]
    }
}

fn gesture_paste_open_row_current(results: &LauncherSearchResults, query: &str, row: &LauncherSearchResult,
    generation: u64, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> bool {
    let effective = multi_launcher::common::query::split_action_filters(query).0;
    results.resolve_result(generation, 0, query).is_some_and(|first| first == *row
        && matches!(&first.origin, LauncherResultOrigin::Provider(name) if name == PROVIDER)
        && current_provider(query, &first.action, enabled, caps)
        && opener(&effective).as_ref() == Some(&first.action)
        && super::search_providers::search_routed([&OpenPlugin as &dyn multi_launcher::plugin::Plugin], query, enabled, caps)
            .iter().any(|(provider, action)| provider == PROVIDER && action == &first.action))
}

fn gesture_paste_source_current(root: &RootWindow, source: &utility_host::ColdUtilityOrigin, lease: &AtomicBool,
    window: &Window, cx: &App, modal: bool) -> bool {
    !modal && !window.has_active_prompt() && !root.root_menu_or_dialog_open(&window.context_stack())
        && lease.load(Ordering::Acquire) && source.host.window_id() == window.window_handle().window_id()
        && root.root_window.is_some_and(|host| host.window_id() == source.host.window_id())
        && root.native_window == Some(source.native) && checked_native_window(window).ok().flatten() == Some(source.native)
        && current_foreground_identity() == Some(source.native.identity)
        && json_utility::native_host_current(&root.root_visibility, source.revision, Some(source.native), false)
        && window.is_window_active() && source.focus.is_focused(window)
        && root.external_owner_is_current(Some(&source.focus), window, cx)
}

fn gesture_paste_popup_current(view: &PasteSequencesView, mount: &utility_mount::MountReceipt, native: NativeWindow,
    window: &mut Window, cx: &mut App) -> bool {
    let contexts = window.context_stack();
    (view.open || view.suspended) && view.popout && !view.rehosting && !view.busy() && !view.draft_blocked()
        && view.mount.is_current() && view.mount.matches(mount) && view.host.window_id() == window.window_handle().window_id()
        && view.native == Some(native) && checked_native_window(window).ok().flatten() == Some(native)
        && !window.has_active_dialog(cx) && !window.has_active_prompt()
        && !context_stack_has_primary(&contexts, "PopupMenu") && !context_stack_has_primary(&contexts, "Dialog")
        && !context_stack_has_primary(&contexts, "AlertDialog")
}

fn gesture_paste_popup_attempt_current(issued: u64, current: u64, prior: (bool, bool), live: (bool, bool)) -> bool {
    issued == current && prior == live
}

enum StepEditor {
    Literal(Entity<TextareaState>),
    Reference(Step),
}
struct DraftEditor {
    source: SequenceDraft,
    name: Entity<InputState>,
    delay: Entity<InputState>,
    start_chord: Entity<InputState>,
    steps: Vec<(u64, StepEditor)>,
    next_step: u64,
    selected: Option<u64>,
    reveal_step: Option<u64>,
}

// The outer scroll owns the header, optional picker, step heading and each
// step row. Resolve the stable ID at render time, after any reorder.
fn step_reveal_child<T>(steps: &[(u64, T)], selected: Option<u64>, reveal: Option<u64>, picker: bool) -> Option<usize> {
    let id = reveal.filter(|id| Some(*id) == selected)?;
    let index = steps.iter().position(|(key, _)| *key == id)?;
    let picker_rows = if picker { 1 } else { 0 };
    Some(2 + picker_rows + index)
}

enum AuthoringChange {
    Save(SequenceDraft),
    Remove(SequenceId),
}

enum StartBindingEdit {
    Keep,
    Set(Option<HotkeyChord>),
    Invalid,
}

struct RemoveConfirmation {
    id: SequenceId,
    revision: u64,
    binding: Option<HotkeyChord>,
    mount: utility_mount::MountReceipt,
}

impl RemoveConfirmation {
    fn is_shown(shown: &Arc<Self>, current: Option<&Arc<Self>>) -> bool {
        current.is_some_and(|current| Arc::ptr_eq(shown, current))
    }

    fn matches_snapshot(&self, snapshot: &SequenceSnapshot) -> bool {
        snapshot.revision() == self.revision
            && snapshot.sequence(self.id).is_some_and(|sequence| sequence.hotkey == self.binding)
    }
}

fn start_binding_edit(actual: Option<&HotkeyChord>, input: &str) -> StartBindingEdit {
    let desired = if input.trim().is_empty() { None } else {
        match HotkeyChord::new(input) {
            Ok(chord) => Some(chord),
            Err(_) => return StartBindingEdit::Invalid,
        }
    };
    if desired.as_ref() == actual { StartBindingEdit::Keep } else { StartBindingEdit::Set(desired) }
}

fn prepare_authoring_change(
    current: &SequenceSnapshot,
    change: AuthoringChange,
) -> Result<(SequenceSnapshot, Option<SequenceId>), String> {
    let mut candidate = current.clone();
    let selected = match change {
        AuthoringChange::Save(draft) => {
            let binding = draft
                .id
                .and_then(|id| current.sequence(id))
                .and_then(|sequence| sequence.hotkey.as_ref());
            if draft.hotkey.as_ref() != binding {
                return Err(
                    "Changing a start hotkey requires the playback shortcut editor.".into(),
                );
            }
            Some(candidate.upsert(draft).map_err(|error| error.to_string())?)
        }
        AuthoringChange::Remove(id) => {
            if current
                .sequence(id)
                .is_none_or(|sequence| sequence.hotkey.is_some())
                || !candidate.remove(id)
            {
                return Err("This sequence changed or still has a start shortcut. Clear the shortcut and save before removing it.".into());
            }
            None
        }
    };
    Ok((candidate, selected))
}

fn parse_delay_ms(text: &str) -> Result<u32, String> {
    text.trim().parse::<u32>().ok()
        .filter(|value| *value <= MAX_SEQUENCE_DELAY_MS)
        .ok_or_else(|| format!("Enter a whole number from 0 to {MAX_SEQUENCE_DELAY_MS} ms for the delay."))
}

fn set_playback_mode(draft: &mut SequenceDraft, mode: PlaybackMode, delay: &str) -> Result<(), String> {
    // Paste-to-Advance ignores the delay during playback but still saves it.
    // Validate before the field becomes read-only, leaving failed edits recoverable.
    if mode == PlaybackMode::PasteToAdvance {
        draft.delay_ms = parse_delay_ms(delay)?;
    }
    draft.mode = mode;
    Ok(())
}

impl DraftEditor {
    fn new(
        draft: SequenceDraft,
        window: &mut Window,
        cx: &mut Context<PasteSequencesView>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).default_value(draft.name.clone()));
        let delay =
            cx.new(|cx| InputState::new(window, cx).default_value(draft.delay_ms.to_string()));
        let start_chord = cx.new(|cx| InputState::new(window, cx)
            .default_value(draft.hotkey.as_ref().map(HotkeyChord::as_str).unwrap_or_default()));
        let mut editor = Self {
            source: draft,
            name,
            delay,
            start_chord,
            steps: Vec::new(),
            next_step: 0,
            selected: None,
            reveal_step: None,
        };
        for step in std::mem::take(&mut editor.source.steps) {
            editor.add_step(step, window, cx);
        }
        editor.selected = None;
        editor.reveal_step = None;
        editor
    }

    fn add_step(&mut self, step: Step, window: &mut Window, cx: &mut Context<PasteSequencesView>) {
        self.next_step += 1;
        self.selected = Some(self.next_step);
        self.reveal_step = self.selected;
        let editor = match step {
            Step::LiteralText { text } => StepEditor::Literal(cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(2, 5)
                    .default_value(text)
            })),
            reference => StepEditor::Reference(reference),
        };
        self.steps.push((self.next_step, editor));
    }

    fn compose(&self, cx: &App) -> Result<SequenceDraft, String> {
        let mut draft = self.source.clone();
        draft.name = self.name.read(cx).value().to_string();
        draft.delay_ms = parse_delay_ms(self.delay.read(cx).value().as_str())?;
        draft.steps = self
            .steps
            .iter()
            .map(|(_, step)| match step {
                StepEditor::Literal(input) => Step::LiteralText {
                    text: input.read(cx).value().to_string(),
                },
                StepEditor::Reference(step) => step.clone(),
            })
            .collect();
        Ok(draft)
    }

    fn index(&self, key: u64) -> Option<usize> {
        self.steps.iter().position(|(id, _)| *id == key)
    }
    fn move_selected(&mut self, delta: isize) -> bool {
        let Some(index) = self.selected.and_then(|id| self.index(id)) else {
            return false;
        };
        if let Some(next) = index
            .checked_add_signed(delta)
            .filter(|&next| next < self.steps.len() && next != index)
        {
            self.steps.swap(index, next);
            self.reveal_step = self.selected;
            return true;
        }
        false
    }

    fn remove(&mut self, key: u64) {
        if let Some(index) = self.index(key) {
            self.steps.remove(index);
            if self.selected == Some(key) {
                self.selected = None;
            }
            if self.reveal_step == Some(key) { self.reveal_step = None; }
        }
    }

    fn take_reveal_child(&mut self, picker: bool) -> Option<usize> {
        step_reveal_child(&self.steps, self.selected, self.reveal_step.take(), picker)
    }
}

struct GesturePasteOpen {
    receipt: gesture_query::GesturePasteOpenReceipt,
    source: utility_host::ColdUtilityOrigin,
    focus_lease: Arc<AtomicBool>,
    _focus_guard: Subscription,
    owner: EntityId,
    mount: utility_mount::MountReceipt,
    previous: Option<Entity<PasteSequencesView>>,
}

pub(super) struct PasteSequencesView {
    pub(super) root: WeakEntity<RootWindow>,
    pub(super) host: AnyWindowHandle,
    native: Option<NativeWindow>,
    admission: Arc<RestartAdmission>,
    owner: utility_mount::MountOwner,
    mount: utility_mount::MountReceipt,
    pub(super) open: bool,
    suspended: bool,
    pub(super) popout: bool,
    pub(super) rehosting: bool,
    focus: FocusHandle,
    title_focus: FocusHandle,
    resize_focus: FocusHandle,
    collapsed: bool,
    outer_scroll: ScrollHandle,
    pending_scroll: Option<Point<Pixels>>,
    restore_focus: Option<FocusHandle>,
    last_editor_focus: Option<FocusHandle>,
    editor_host: WindowId,
    transfer: Option<transfer::Transfer>,
    gesture_open: Option<GesturePasteOpen>,
    popup_activation_revision: u64,
    invocation: Option<SequenceInvocationContext>,
    snapshot: Option<SequenceSnapshot>,
    draft: DraftEditor,
    preview: preview::DraftPreview,
    preparation: Option<Arc<()>>,
    picker: Option<picker_view::PickerView>,
    prompt: Option<prompt_view::PromptView>,
    draft_subscriptions: Vec<Subscription>,
    pending_write: Option<Arc<()>>,
    reset_after_removal: bool,
    restore_start_chord_after_save: bool,
    status: Option<String>,
    pub(super) presentation_error: Option<String>,
    pub(super) geometry_error: Option<String>,
    remove_confirmation: Option<Arc<RemoveConfirmation>>,
    jump: scoped_jump::ScopedJump,
    jump_scope: Option<jump::Scope>,
    jump_draft: Option<std::rc::Rc<std::cell::RefCell<JumpGeometryDraft>>>,
    jump_focus: std::cell::RefCell<std::collections::HashMap<String, FocusHandle>>,
}

impl PasteSequencesView {
    fn begin_popup_activation(&mut self) -> u64 {
        self.popup_activation_revision = self.popup_activation_revision.wrapping_add(1).max(1);
        self.popup_activation_revision
    }

    fn gesture_open_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open.as_ref().is_none_or(|open| open.mount.is_current() && open.mount.matches(&self.mount)
            && root.paste_sequences.as_ref().is_some_and(|view| view.entity_id() == open.owner)
            && open.receipt.current(root, cx))
    }

    pub(super) fn gesture_source_current(&self, root: &RootWindow, window: &Window, cx: &App, modal: bool) -> bool {
        self.gesture_open_current(root, cx) && self.gesture_open.as_ref().is_none_or(|open| {
            gesture_paste_source_current(root, &open.source, &open.focus_lease, window, cx, modal)
        })
    }

    pub(super) fn gesture_transfer_commit_current(&self, root: &RootWindow, cx: &App) -> bool {
        self.gesture_open_current(root, cx) && self.gesture_open.as_ref().is_none_or(|_| {
            self.rehosting && !self.busy() && !self.rehost_blocked() && self.native.is_some_and(|native| {
                root.paste_sequences_popup.as_ref().is_some_and(|popup| popup.window.window_id() == self.host.window_id()
                    && popup.native == Some(native)) && current_foreground_identity() == Some(native.identity)
            })
        })
    }

    fn rollback_gesture_open(&mut self, cx: &mut Context<Self>) {
        let Some(open) = self.gesture_open.take() else { return; };
        if !open.mount.is_current() || !open.mount.matches(&self.mount) || self.popout || self.transfer.is_some() { return; }
        let mount = floating_workspace::MountIdentity {
            generation: self.mount.generation(), session_epoch: self.mount.owner_identity(),
        };
        self.open = false;
        self.owner.retire();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                if root.paste_sequences.as_ref().is_some_and(|view| view.entity_id() == open.owner && !view.read(cx).open)
                    && root.floating_workspace.mounted_identity(FLOATING_KEY).is_none_or(|current| current == mount) {
                    root.floating_workspace.unmount(FLOATING_KEY);
                    root.paste_sequences = open.previous;
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    pub(super) fn set_rehosting_with_gesture(&mut self, value: bool, cx: &mut Context<Self>) {
        self.rehosting = value;
        if !value && self.gesture_open.is_some() {
            if self.popout { self.gesture_open = None; }
            else { self.rollback_gesture_open(cx); }
        }
        cx.notify();
    }

    /// Reveal a saved directory destination without replacing an unsaved draft.
    pub(super) fn reveal_directory_sequence(
        &mut self,
        id: SequenceId,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), &'static str> {
        if self.busy() || self.rehosting || self.suspended || self.draft_blocked() {
            return Err(WAIT);
        }
        let snapshot = self.snapshot.as_ref().ok_or("The saved sequence list is unavailable.")?;
        let current = self.draft.compose(cx).map_err(|_| "Save or discard the current sequence draft first.")?;
        check_directory_sequence(snapshot, &current, id, revision)?;
        self.select(id, revision, window, cx);
        Ok(())
    }

    fn new(
        root: WeakEntity<RootWindow>,
        admission: Arc<RestartAdmission>,
        native: Option<NativeWindow>,
        invocation: Option<SequenceInvocationContext>,
        loaded: Result<SequenceSnapshot, String>,
        jump_controller: JumpModeController,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let (snapshot, status) = match loaded {
            Ok(s) => (Some(s), None),
            Err(e) => (None, Some(e)),
        };
        let mut view = Self {
            root,
            host: window.window_handle(),
            native,
            admission,
            owner,
            mount,
            open: true,
            suspended: false,
            popout: false,
            rehosting: false,
            focus: cx.focus_handle(),
            title_focus: cx.focus_handle(),
            resize_focus: cx.focus_handle(),
            collapsed: false,
            outer_scroll: ScrollHandle::new(),
            pending_scroll: None,
            restore_focus: None,
            last_editor_focus: None,
            editor_host: window.window_handle().window_id(),
            transfer: None,
            gesture_open: None,
            popup_activation_revision: 0,
            invocation,
            snapshot,
            pending_write: None,
            reset_after_removal: false,
            restore_start_chord_after_save: false,
            status,
            draft: DraftEditor::new(SequenceDraft::new("New sequence", vec![]), window, cx),
            preview: preview::DraftPreview::default(),
            preparation: None,
            picker: None,
            prompt: None,
            draft_subscriptions: Vec::new(),
            presentation_error: None,
            geometry_error: None,
            remove_confirmation: None,
            jump: scoped_jump::ScopedJump::new("paste-sequences", jump_controller),
            jump_scope: None,
            jump_draft: None,
            jump_focus: Default::default(),
        };
        view.watch_draft_inputs(cx);
        view
    }

    pub(super) fn receipt(&self) -> utility_mount::MountReceipt {
        self.mount.clone()
    }
    pub(super) fn mounted(&self, id: WindowId, popout: bool) -> bool {
        self.open && self.popout == popout && self.host.window_id() == id && self.mount.is_current()
    }
    pub(super) fn owns_focus(&self, window: &Window, cx: &App) -> bool {
        self.open
            && (self.focus.contains_focused(window, cx)
                || (!self.popout
                    && (self.title_focus.contains_focused(window, cx)
                        || self.resize_focus.is_focused(window))))
    }
    fn live(&self, receipt: &utility_mount::MountReceipt, window: &Window) -> bool {
        self.mounted(window.window_handle().window_id(), self.popout)
            && self.mount.matches(receipt)
            && !self.rehosting
            && !self.busy()
            && !self.reset_after_removal
            && !self.admission.is_fenced()
    }
    pub(super) fn replace(
        &mut self,
        host: AnyWindowHandle,
        native: Option<NativeWindow>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.defer_retire_preparation(cx);
        let controller = prompt_view::take_jump_controller(&mut self.jump.controller);
        self.jump = scoped_jump::ScopedJump::new("paste-sequences", controller);
        self.jump_scope = None;
        self.jump_draft = None;
        self.jump_focus.borrow_mut().clear();
        let carry_gesture = self.transfer.is_some() && self.gesture_open.as_ref()
            .is_some_and(|open| open.mount.is_current() && open.mount.matches(&self.mount));
        self.mount = self.owner.attach();
        if carry_gesture && let Some(open) = self.gesture_open.as_mut() { open.mount = self.mount.clone(); }
        self.host = host;
        self.native = native;
        self.focus = cx.focus_handle();
        self.title_focus = cx.focus_handle();
        self.resize_focus = cx.focus_handle();
    }
    pub(super) fn busy(&self) -> bool {
        self.pending_write.is_some()
    }
    pub(super) fn fenced(&self) -> bool {
        self.admission.is_fenced()
    }
    pub(super) fn shutdown(&mut self, cx: &mut Context<Self>) {
        self.defer_retire_preparation(cx);
        self.open = false;
        self.suspended = false;
        self.invocation.take();
        self.preview.clear();
        self.picker.take();
        if let Some(prompt) = self.prompt.take() {
            let mut controller = prompt.take_jump();
            self.jump.controller.held_owned_vkeys.extend(controller.held_owned_vkeys.drain());
        }
        let held = std::mem::take(&mut self.jump.controller.held_owned_vkeys);
        if !held.is_empty() {
            let root = self.root.clone();
            cx.defer(move |app| {
                let _ = root.update(app, |root, _| root.search_jump_mode.held_owned_vkeys.extend(held));
            });
        }
        self.draft_subscriptions.clear();
        self.owner.retire();
        self.jump.controller.retire();
        *self.jump.frame.borrow_mut() = None;
        self.jump_scope = None;
        cx.notify();
    }

    pub(super) fn focus_host(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor_host != window.window_handle().window_id() {
            return;
        }
        if let Some(offset) = self.pending_scroll.take() {
            self.outer_scroll.set_offset(offset);
        }
        if let Some(focus) = self.restore_focus.take() {
            focus.focus(window, cx);
        } else if !self.owns_focus(window, cx) {
            if self.collapsed && !self.popout {
                self.title_focus.focus(window, cx);
            } else {
                self.draft.name.focus_handle(cx).focus(window, cx);
            }
        }
    }

    pub(super) fn focus_dock_frame(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.mounted(window.window_handle().window_id(), false) {
            return false;
        }
        self.title_focus.focus(window, cx);
        self.title_focus.is_focused(window)
    }

    pub(super) fn request_rehost(&mut self, popout: bool, cx: &mut Context<Self>) {
        self.request_rehost_with_activation(popout, true, cx);
    }

    fn request_rehost_with_activation(&mut self, popout: bool, activate: bool, cx: &mut Context<Self>) {
        if self.busy()
            || self.rehost_blocked()
            || self.rehosting
            || self.popout == popout
            || self.fenced()
            || !self.mount.is_current()
        {
            return;
        }
        let Some(root) = self.root.upgrade() else {
            return;
        };
        let visibility_revision = root
            .read(cx)
            .root_visibility
            .request_revision
            .load(Ordering::Acquire);
        let gesture = self.native.map(|source| hash_dock::Gesture {
            source,
            foreground_authorized: activate && native_window_is_valid(source)
                && current_foreground_identity() == Some(source.identity),
            visibility_revision,
        });
        self.pending_scroll = Some(self.outer_scroll.offset());
        self.rehosting = true;
        self.jump_scope = None;
        self.jump.controller.retire();
        *self.jump.frame.borrow_mut() = None;
        let source = self.receipt();
        let root = self.root.clone();
        cx.spawn(async move |_, cx| {
            let _ = root.update(cx, |root, cx| {
                root.start_paste_sequences_rehost(popout, gesture, source, cx)
            });
        })
        .detach();
        cx.notify();
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.live(&self.mount, window) {
            return;
        }
        if self.prompt.is_some() {
            return;
        }
        if self.popout {
            let _ = self
                .root
                .update(cx, |root, cx| root.drain_paste_sequences_geometry(cx, true));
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

    fn select(
        &mut self,
        id: SequenceId,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sequence) = self
            .snapshot
            .as_ref()
            .filter(|s| s.revision() == revision)
            .and_then(|s| s.sequence(id))
        else {
            return;
        };
        self.jump_scope = None;
        self.jump.controller.retire();
        *self.jump.frame.borrow_mut() = None;
        self.draft = DraftEditor::new(SequenceDraft::from_sequence(sequence), window, cx);
        self.preview.clear();
        self.watch_draft_inputs(cx);
        self.last_editor_focus = None;
        self.restore_focus = None;
        self.remove_confirmation = None;
        self.status = None;
        cx.notify();
    }

    fn commit(&mut self, remove: Option<SequenceId>, cx: &mut Context<Self>) {
        let Some(current) = self.snapshot.as_ref() else {
            return;
        };
        let Some(path) = self.root.upgrade().map(|root| {
            root.read(cx).app_data_root.path().join(PASTE_SEQUENCES_FILE)
        }) else {
            self.status = Some("The sequence profile is unavailable.".into());
            cx.notify();
            return;
        };
        let bound_remove = remove.filter(|id| current.sequence(*id).is_some_and(|sequence| sequence.hotkey.is_some()));
        let change = match remove {
            Some(id) => AuthoringChange::Remove(id),
            None => match self.draft.compose(cx) {
                Ok(draft) => AuthoringChange::Save(draft),
                Err(message) => {
                    self.preview = preview::DraftPreview::Error(message);
                    cx.notify();
                    return;
                }
            },
        };
        let (mut candidate, selected) =
            match if bound_remove.is_some() { Ok((current.clone(), None)) }
                else { prepare_authoring_change(current, change) } {
                Ok(candidate) => candidate,
                Err(error) => {
                    self.status = Some(error);
                    cx.notify();
                    return;
                }
            };
        let Some(permit) = self.admission.admit() else {
            return;
        };
        let binding = selected.map_or(StartBindingEdit::Keep, |id| start_binding_edit(
            candidate.sequence(id).and_then(|sequence| sequence.hotkey.as_ref()),
            self.draft.start_chord.read(cx).value().as_str(),
        ));
        #[cfg(windows)]
        let route = if bound_remove.is_some() || matches!(&binding, StartBindingEdit::Set(_)) {
            let editor = cx.entity_id();
            self.root.upgrade().and_then(|root| {
                let root = root.read(cx);
                let lease = root.reserve_paste_shortcut_edit_for(cx, Some(editor))?;
                Some((lease, root.invocation.clone(), root.app_data_root.clone(), root.settings_path.clone(), root.restart_admission.clone()))
            })
        } else { None };
        #[cfg(windows)]
        let can_remove_binding = route.is_some();
        #[cfg(not(windows))]
        let can_remove_binding = false;
        if bound_remove.is_some() && !can_remove_binding {
            self.status = Some("Unable to remove the saved shortcut while playback or a shortcut edit is busy or unavailable.".into());
            cx.notify();
            return;
        }
        let operation = Arc::new(());
        self.pending_write = Some(operation.clone());
        self.remove_confirmation = None;
        let mount = self.receipt();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let store = SequenceStore::new(path);
                    #[cfg(windows)]
                    let mut route = route;
                    #[cfg(windows)]
                    if let Some(id) = bound_remove {
                        let (mut lease, owner, root, settings, admission) = route.take()
                            .ok_or_else(|| "The saved shortcut editor is unavailable.".to_owned())?;
                        let (snapshot, result) = invocation_reconfigure::edit_saved_start_binding(&owner, &root,
                            &settings, &store, candidate, id, invocation_reconfigure::SavedStartEdit::Remove, &admission);
                        let removed = result.is_ok();
                        let status = match result {
                            Ok(()) => "Sequence removed. Its start shortcut was retired.".into(),
                            Err(error) => {
                                if error.uncertain { lease.mark_uncertain(); }
                                error.message
                            }
                        };
                        let catalog = store.load().ok().map(|current| current.saved_sequence_catalog());
                        return Ok((snapshot, Some(status), false, removed, catalog));
                    }
                    store.commit(&mut candidate).map_err(|error| error.to_string())?;
                    let (snapshot, binding_status, restore_chord) = match binding {
                        StartBindingEdit::Keep => (candidate, None, false),
                        StartBindingEdit::Invalid => (candidate, Some("Sequence content saved. The start shortcut is invalid; the previous binding was kept.".into()), true),
                        StartBindingEdit::Set(chord) => {
                            #[cfg(windows)]
                            if let Some((mut lease, owner, root, settings, admission)) = route
                                && let Some(id) = selected
                            {
                                let (snapshot, result) = invocation_reconfigure::edit_saved_start_binding(&owner, &root,
                                    &settings, &store, candidate, id, invocation_reconfigure::SavedStartEdit::Set(chord), &admission);
                                let (status, restore_chord) = match result {
                                    Ok(()) => ("Sequence saved. The start shortcut was updated.".into(), true),
                                    Err(error) => {
                                        if error.uncertain { lease.mark_uncertain(); }
                                        (format!("Sequence content saved. {}", error.message), !error.uncertain)
                                    }
                                };
                                return Ok((snapshot, Some(status), restore_chord, false, None));
                            }
                            #[cfg(not(windows))]
                            let _ = chord;
                            (candidate, Some("Sequence content saved. The previous start shortcut was kept. Finish playback before changing a shortcut.".into()), true)
                        }
                    };
                    Ok::<_, String>((snapshot, binding_status, restore_chord, remove.is_some(), None))
                })
                .await;
            let _ = this.update(cx, |view, cx| {
                if !view
                    .pending_write
                    .as_ref()
                    .is_some_and(|pending| Arc::ptr_eq(pending, &operation))
                {
                    return;
                }
                view.pending_write = None;
                let live = view.open && view.mount.matches(&mount) && mount.is_current();
                match result {
                    Ok((snapshot, binding_status, restore_chord, removed, catalog)) => {
                        let catalog = catalog.unwrap_or_else(|| snapshot.saved_sequence_catalog());
                        let root = view.root.clone();
                        cx.defer(move |app| {
                            let _ = root.update(app, |root, cx| {
                                if root.search_catalog.providers.publish_paste_sequence_catalog(catalog) {
                                    let query = root.query.read(cx).value().to_string();
                                    root.refresh_launcher_results(query, cx);
                                }
                            });
                        });
                        view.snapshot = Some(snapshot);
                        if live {
                            if let Some(id) = selected {
                                // Keep the same editor entities and undo state after Save.
                                view.draft.source.id = Some(id);
                                view.draft.source.hotkey = view.snapshot.as_ref().and_then(|snapshot| snapshot.sequence(id))
                                    .and_then(|sequence| sequence.hotkey.clone());
                                view.restore_start_chord_after_save = restore_chord;
                            } else if removed {
                                view.reset_after_removal = true;
                                view.preview.clear();
                            }
                            view.status = binding_status.or_else(|| Some(
                                if selected.is_some() {
                                    "Sequence saved."
                                } else {
                                    "Sequence removed."
                                }
                                .into(),
                            ));
                        }
                    }
                    Err(error) if live => view.status = Some(error),
                    Err(_) => {}
                }
                drop(permit);
                let _ = view.root.update(cx, |root, cx| {
                    root.refresh_hotkey_directory(cx);
                    cx.notify();
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

fn check_directory_sequence(
    snapshot: &SequenceSnapshot,
    current: &SequenceDraft,
    id: SequenceId,
    revision: u64,
) -> Result<(), &'static str> {
    if snapshot.revision() != revision
        || snapshot.sequences().iter().filter(|sequence| sequence.id == id).count() != 1
    {
        return Err("The saved sequence changed after the directory was published.");
    }
    let clean = current.id.and_then(|selected| snapshot.sequence(selected))
        .is_some_and(|sequence| *current == SequenceDraft::from_sequence(sequence));
    if !(clean || *current == SequenceDraft::new("New sequence", vec![])) {
        return Err("Save or discard the current sequence draft first.");
    }
    Ok(())
}

#[derive(Clone)]
pub(super) struct PlaybackSettingsOrigin {
    editor: WeakEntity<PasteSequencesView>,
    mount: utility_mount::MountReceipt,
    host: AnyWindowHandle,
    native: NativeWindow,
    popout: bool,
    focus: FocusHandle,
}

impl PlaybackSettingsOrigin {
    pub(super) fn current(&self, root: &RootWindow, cx: &App) -> bool {
        self.editor.upgrade().is_some_and(|editor| {
            root.paste_sequences.as_ref().is_some_and(|current| current == &editor)
                && {
                    let view = editor.read(cx);
                    view.mounted(self.host.window_id(), self.popout)
                        && view.mount.matches(&self.mount)
                        && !view.suspended && !view.rehosting && !view.busy() && !view.draft_blocked()
                        && !view.admission.is_fenced()
                        && (!self.popout || view.native == Some(self.native))
                }
        })
    }

    pub(super) fn restore(
        self,
        root: &RootWindow,
        settings_native: Option<NativeWindow>,
        retiring: Option<RetiringHashWindow>,
        window: &mut Window,
        cx: &mut Context<RootWindow>,
    ) -> bool {
        if self.host.window_id() == window.window_handle().window_id() {
            self.focus.focus(window, cx);
            return true;
        }
        let Some(source) = settings_native else { return false; };
        let weak = cx.entity().downgrade();
        let settings_entry = root.settings_entry_epoch.receipt();
        let epoch = root.search_command_epoch;
        let signal = root.search_command_epoch_signal.clone();
        let admission = root.restart_admission.clone();
        let mount = self.mount.clone();
        let destination = self.native;
        cx.spawn(async move |_, cx| {
            let foreground = current_foreground_identity();
            let returned = if !settings_entry.is_current() {
                false
            } else if foreground == Some(destination.identity) {
                true
            } else if foreground == Some(source.identity) {
                let activation_entry = settings_entry.clone();
                cx.background_executor().spawn(async move {
                    activate_for_secondary_window_if(&signal, epoch, destination, Some(source.identity),
                        &|| activation_entry.is_current() && mount.is_current() && !admission.is_fenced())
                }).await
            } else {
                false
            };
            if returned && let (Some(editor), Some(root)) = (self.editor.upgrade(), weak.upgrade()) {
                let _ = update_kit_window_content(self.host, &editor, cx, |view, window, cx| {
                    if settings_entry.is_current() && !root.read(cx).settings_editor.open
                        && view.live(&self.mount, window)
                        && current_foreground_identity() == Some(destination.identity)
                    {
                        self.focus.focus(window, cx);
                    }
                });
            }
            // Keep the closing Settings HWND alive until the checked foreground
            // transfer has had a chance to use it as the source.
            if let Some(retiring) = retiring {
                let id = retiring.window.window_id();
                let removed = remove_and_wait_for_hash_window(cx, retiring).await;
                let _ = weak.update(cx, |root, cx| {
                    if root.settings_host.paste_focus_return_window == Some(id) {
                        root.settings_host.paste_focus_return_window = None;
                    }
                    if removed {
                        root.settings_host.retiring.retain(|item| item.window.window_id() != id);
                    }
                    cx.notify();
                });
            }
        }).detach();
        true
    }
}

impl PasteSequencesView {
    fn open_playback_settings(&self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(root) = self.root.upgrade() else { return; };
        let Some(native) = (if self.popout { self.native } else { root.read(cx).native_window }) else { return; };
        let foreground = current_foreground_identity() == Some(native.identity);
        if !playback_settings_entry_allowed(self.live(&self.mount, window) && !self.suspended,
            self.owns_focus(window, cx), window.is_window_active() && foreground, window.has_active_dialog(cx))
        {
            return;
        }
        let origin = PlaybackSettingsOrigin {
            editor: cx.entity().downgrade(),
            mount: self.receipt(),
            host: self.host,
            native,
            popout: self.popout,
            focus: window.focused(cx).unwrap_or_else(|| self.focus.clone()),
        };
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| root.open_paste_playback_settings(origin, window, cx));
        });
    }
}

fn playback_settings_entry_allowed(current: bool, owns_focus: bool, foreground: bool, dialog: bool) -> bool {
    current && owns_focus && foreground && !dialog
}

impl RootWindow {
    pub(super) fn open_directory_paste(
        &mut self,
        snapshot: SequenceSnapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.paste_sequences.as_ref().is_some_and(|view| view.read(cx).open) { return; }
        if self.restart_admission.is_fenced() || self.paste_sequences.as_ref().is_some_and(|view| view.read(cx).busy()) { return; }
        let root = cx.weak_entity();
        let admission = self.restart_admission.clone();
        let native = self.native_window;
        let jump = self.search_jump_mode.fresh();
        let view = cx.new(|cx| PasteSequencesView::new(root, admission, native, None, Ok(snapshot), jump, window, cx));
        self.paste_sequences = Some(view);
        self.raise_paste_sequences_workspace(window, cx);
        cx.notify();
    }

    fn open_paste_playback_settings(&mut self, origin: PlaybackSettingsOrigin, window: &mut Window, cx: &mut Context<Self>) {
        let owns_focus = origin.editor.upgrade().is_some_and(|editor| editor.read(cx).owns_focus(window, cx));
        if !playback_settings_entry_allowed(
            origin.current(self, cx) && window.window_handle().window_id() == origin.host.window_id(),
            owns_focus, window.is_window_active() && current_foreground_identity() == Some(origin.native.identity),
            window.has_active_dialog(cx),
        ) { return; }
        if !origin.popout {
            self.deliver_paste_playback_settings(origin, window, cx);
            return;
        }
        let (Some(handle), Some(destination)) = (self.root_window, self.native_window) else { return; };
        let Some(permit) = self.restart_admission.admit() else { return; };
        let visibility = self.root_visibility.clone();
        let weak = cx.entity().downgrade();
        let epoch = self.search_command_epoch;
        let gesture = hash_dock::Gesture {
            source: origin.native,
            foreground_authorized: true,
            visibility_revision: visibility.request_revision.load(Ordering::Acquire),
        };
        cx.spawn(async move |_, cx| {
            let _permit = permit;
            let Some((ack, accepted_revision)) = visibility.request_utility_visible(
                utility_mount::UtilityKind::PastePlaybackSettings,
                gesture,
                origin.mount.clone(),
            ) else { return; };
            let _ = ack.wait().await;
            let revision = accepted_revision.load(Ordering::Acquire);
            if revision == 0 { return; }
            let Some(root) = weak.upgrade() else { return; };
            let _ = update_kit_window_content(handle, &root, cx, |root, window, cx| {
                if root.search_command_epoch == epoch
                    && root.native_window == Some(destination)
                    && root.root_window.is_some_and(|current| current.window_id() == handle.window_id())
                    && json_utility::native_host_current(&visibility, revision, Some(destination), false)
                    && current_foreground_identity() == Some(destination.identity)
                    && window.is_window_active() && !window.has_active_dialog(cx)
                    && origin.current(root, cx)
                {
                    root.deliver_paste_playback_settings(origin, window, cx);
                }
            });
        }).detach();
    }

    pub(super) fn paste_settings_source_mount_current(&self, mount: &utility_mount::MountReceipt, cx: &App) -> bool {
        let Some((popup, view)) = self.paste_sequences_popup.as_ref().zip(self.paste_sequences.as_ref()) else {
            return false;
        };
        let view = view.read(cx);
        view.mounted(popup.window.window_id(), true) && view.mount.matches(mount)
            && popup.native.is_some() && popup.native == view.native
            && !view.rehosting && !view.suspended && !view.busy() && !view.draft_blocked()
            && !view.admission.is_fenced()
    }

    fn deliver_paste_playback_settings(&mut self, origin: PlaybackSettingsOrigin, window: &mut Window, cx: &mut Context<Self>) {
        if self.restart_admission.is_fenced() || self.settings_host.transition_pending() || self.settings_host.recovery_pending() {
            return;
        }
        let was_open = self.settings_editor.open;
        let remembered_popout = UtilityToolKey::parse(settings_host::UTILITY_KEY).ok().is_some_and(|key| {
            self.utility_presentations.preference(key) == Some(RememberedPresentation::Popout)
        });
        let initial_position = if !was_open && !origin.popout && !remembered_popout {
            let available = self.root_body_viewport
                .unwrap_or_else(|| root_scroll_viewport_size(self.root_scroll.bounds()));
            self.floating_workspace
                .fitted_rect(FLOATING_KEY, floating::DEFAULT_SIZE, available)
                .and_then(|sibling| floating_workspace::adjacent_right_position(
                    sibling.fitted,
                    settings_editor::default_size(available),
                    available,
                    appearance::current(cx).metrics.panel_padding.max(12.0),
                ))
        } else {
            None
        };
        let attached = self.open_settings_editor(window, cx, SettingsOpenOrigin::Search, initial_position);
        if !self.settings_editor.open { return; }
        if attached {
            self.paste_settings_return = Some(origin);
            self.open_settings_playback_section(window, cx);
            if !was_open {
                self.schedule_remembered_settings_popout(None, None, window, cx);
            }
        } else {
            self.request_settings_popup_entry(settings_host::PopupEntry::PasteSequences(origin), None, window, cx);
        }
    }
}

impl RootWindow {
    fn paste_popup_attempt_current(&self, view: &Entity<PasteSequencesView>, handle: AnyWindowHandle,
        mount: &utility_mount::MountReceipt, target: NativeWindow, attempt: u64, prior: (bool, bool), cx: &App) -> bool {
        self.paste_sequences.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
            && self.paste_sequences_popup.as_ref().is_some_and(|popup|
                popup.window.window_id() == handle.window_id() && popup.native == Some(target))
            && mount.is_current() && {
                let view = view.read(cx);
                view.mount.matches(mount) && view.host.window_id() == handle.window_id() && view.native == Some(target)
                    && view.popout && !view.rehosting
                    && gesture_paste_popup_attempt_current(attempt, view.popup_activation_revision, prior, (view.open, view.suspended))
            }
    }

    fn restore_hidden_paste_popup(&self, view: &Entity<PasteSequencesView>, handle: AnyWindowHandle,
        mount: &utility_mount::MountReceipt, target: NativeWindow, attempt: u64, prior: (bool, bool), cx: &App) {
        if self.paste_popup_attempt_current(view, handle, mount, target, attempt, prior, cx) {
            let _ = set_native_window_visible(target, false);
        }
    }

    fn reveal_paste_sequences_popup(&mut self, cx: &mut Context<Self>) {
        let (Some(popup), Some(view), Some(root_native)) = (
            &self.paste_sequences_popup,
            &self.paste_sequences,
            self.native_window,
        ) else {
            return;
        };
        let Some(native) = popup.native else {
            return;
        };
        if current_foreground_identity() != Some(root_native.identity) || view.read(cx).rehosting {
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        view.update(cx, |view, _| view.begin_popup_activation());
        let handle = popup.window;
        let view = view.clone();
        let mount = view.read(cx).receipt();
        let worker_mount = mount.clone();
        let visibility = self.root_visibility.clone();
        let revision = visibility.request_revision.load(Ordering::Acquire);
        let command_epoch = self.search_command_epoch;
        let epoch = self.search_command_epoch_signal.clone();
        let admission = self.restart_admission.clone();
        cx.spawn(async move |root, cx| {
            let _permit = permit;
            let activated = cx
                .background_executor()
                .spawn(async move {
                    if !worker_mount.is_current()
                        || admission.is_fenced()
                        || !json_utility::native_host_current(&visibility, revision, Some(root_native), false)
                        || current_foreground_identity() != Some(root_native.identity)
                        || set_native_window_visible(native, true).is_err()
                    {
                        return false;
                    }
                    activate_for_secondary_window_if(
                        &epoch,
                        command_epoch,
                        native,
                        Some(root_native.identity),
                        &|| {
                            worker_mount.is_current()
                                && !admission.is_fenced()
                                && json_utility::native_host_current(
                                    &visibility,
                                    revision,
                                    Some(root_native),
                                    false,
                                )
                        },
                    )
                })
                .await;
            if activated && current_foreground_identity() == Some(native.identity) {
                let _ = update_kit_window_content(handle, &view, cx, |view, window, cx| {
                    if view.live(&mount, window) {
                        view.focus_host(window, cx);
                    }
                });
            }
        })
        .detach();
    }

    pub(super) fn gesture_paste_open_current(&self, query: &str, row: &LauncherSearchResult, generation: u64, cx: &App) -> bool {
        self.playback_shortcut_owner_current() && !self.plugin_membership_uncertain
            && !self.plugin_membership_pending.is_some_and(|plugin| plugin.id() == PROVIDER)
            && !self.plugin_editor.as_ref().is_some_and(|view| view.read(cx).pending)
            && self.query.read(cx).value().as_str() == query
            && gesture_paste_open_row_current(&self.launcher_results, query, row, generation,
                self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }

    #[cfg(windows)]
    pub(super) fn open_gesture_paste(&mut self, receipt: gesture_query::GesturePasteOpenReceipt,
        window: &mut Window, cx: &mut Context<Self>) {
        let Some(native) = self.native_window else { return; };
        let Some(focus) = window.focused(cx) else { return; };
        let source = utility_host::ColdUtilityOrigin { host: window.window_handle(), native, focus: focus.clone(),
            revision: self.root_visibility.request_revision.load(Ordering::Acquire) };
        let modal = window.has_active_dialog(cx);
        let initial_lease = Arc::new(AtomicBool::new(true));
        if !receipt.current(self, cx) || !self.query.focus_handle(cx).is_focused(window)
            || !gesture_paste_source_current(self, &source, &initial_lease, window, cx, modal) { return; }
        let existing = self.paste_sequences.clone();
        if let Some(popup) = &self.paste_sequences_popup {
            let (Some(view), Some(target)) = (existing, popup.native) else { return; };
            let handle = popup.window;
            let state = view.read(cx);
            if state.rehosting || state.gesture_open.is_some() || (!state.open && !state.suspended) { return; }
            let mount = state.mount.clone();
            let prior = (state.open, state.suspended);
            let Ok(was_visible) = native_window_is_visible(target) else { return; };
            let target_current = update_kit_window_content(handle, &view, cx, |view, window, cx|
                gesture_paste_popup_current(view, &mount, target, window, cx)).unwrap_or(false);
            let modal = window.has_active_dialog(cx);
            if !target_current || !receipt.current(self, cx)
                || !gesture_paste_source_current(self, &source, &initial_lease, window, cx, modal)
                || !self.paste_sequences.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
                || !self.paste_sequences_popup.as_ref().is_some_and(|popup| popup.window.window_id() == handle.window_id() && popup.native == Some(target))
            { return; }
            let Some(permit) = self.restart_admission.admit() else { return; };
            if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
                && receipt.claim_admitted()) != Some(true) { return; }
            let attempt = view.update(cx, |view, _| view.begin_popup_activation());
            let shown = was_visible || set_native_window_visible(target, true).is_ok();
            let target_current = shown && update_kit_window_content(handle, &view, cx, |view, window, cx|
                gesture_paste_popup_current(view, &mount, target, window, cx)).unwrap_or(false);
            let modal = window.has_active_dialog(cx);
            if !target_current || !receipt.current(self, cx)
                || !self.paste_popup_attempt_current(&view, handle, &mount, target, attempt, prior, cx)
                || !gesture_paste_source_current(self, &source, &initial_lease, window, cx, modal) {
                if !was_visible { self.restore_hidden_paste_popup(&view, handle, &mount, target, attempt, prior, cx); }
                return;
            }
            let guard = Arc::new(AtomicU64::new(1));
            let source_window: &Window = &*window;
            let app: &App = &*cx;
            if !activate_for_secondary_window_if(&guard, 1, target, Some(native.identity), &||
                self.paste_popup_attempt_current(&view, handle, &mount, target, attempt, prior, app)
                    && receipt.current(self, app) && native_window_is_visible(target) == Ok(true)
                    && gesture_paste_source_current(self, &source, &initial_lease, source_window, app, false)) {
                if !was_visible { self.restore_hidden_paste_popup(&view, handle, &mount, target, attempt, prior, cx); }
                return;
            }
            let root = cx.weak_entity();
            cx.spawn(async move |_, cx| {
                let _permit = permit;
                let current = root.update(cx, |root, cx| receipt.current(root, cx)
                    && root.paste_popup_attempt_current(&view, handle, &mount, target, attempt, prior, cx))
                    .unwrap_or(false);
                let settled = current && current_foreground_identity() == Some(target.identity)
                    && update_kit_window_content(handle, &view, cx, |view, window, cx| {
                    if gesture_paste_popup_current(view, &mount, target, window, cx) && window.is_window_active()
                        && current_foreground_identity() == Some(target.identity) {
                        view.suspended = false;
                        view.open = true;
                        if !view.owns_focus(window, cx) { view.focus_host(window, cx); }
                        cx.notify();
                        true
                    } else {
                        false
                    }
                }).unwrap_or(false);
                if !settled && !was_visible {
                    let _ = root.update(cx, |root, cx| root.restore_hidden_paste_popup(&view, handle, &mount, target, attempt, prior, cx));
                }
            }).detach();
            return;
        }
        if let Some(view) = existing.as_ref() {
            let state = view.read(cx);
            if state.busy() || state.rehosting || state.gesture_open.is_some() || state.draft_blocked() { return; }
            if state.open || state.suspended {
                if state.popout || !state.mount.is_current() || state.host.window_id() != window.window_handle().window_id() { return; }
                let Some(permit) = self.restart_admission.admit() else { return; };
                if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
                    && receipt.claim_admitted()) != Some(true) { return; }
                view.update(cx, |view, cx| { view.suspended = false; view.open = true; cx.notify(); });
                self.raise_paste_sequences_workspace(window, cx);
                view.update(cx, |view, cx| view.focus_host(window, cx));
                drop(permit);
                cx.notify();
                return;
            }
        }
        let Some(permit) = self.restart_admission.admit() else { return; };
        if self.root_visibility.claim_without_visibility_request(|| self.root_visibility.is_current(source.revision, true)
            && receipt.claim_admitted()) != Some(true) { return; }
        let previous_mount = existing.as_ref().map(|view| view.read(cx).mount.clone());
        let path = self.app_data_root.path().join(PASTE_SEQUENCES_FILE);
        let lease = Arc::new(AtomicBool::new(true));
        let blur = lease.clone();
        let focus_guard = cx.on_blur(&focus, window, move |_, _, _| blur.store(false, Ordering::Release));
        cx.spawn_in(window, async move |root, cx| {
            let loaded = cx.background_executor().spawn(async move {
                SequenceStore::new(path).load().map_err(|error| error.to_string())
            }).await;
            let _ = root.update_in(cx, |root, window, cx| {
                let modal = window.has_active_dialog(cx);
                let previous_current = match (root.paste_sequences.as_ref(), existing.as_ref(), previous_mount.as_ref()) {
                    (None, None, None) => true,
                    (Some(current), Some(previous), Some(mount)) if current.entity_id() == previous.entity_id() => {
                        let view = current.read(cx);
                        !view.open && !view.suspended && !view.busy() && !view.rehosting && view.mount.matches(mount)
                    }
                    _ => false,
                };
                if !previous_current || !receipt.current(root, cx)
                    || !gesture_paste_source_current(root, &source, &lease, window, cx, modal) { return; }
                let weak = cx.weak_entity();
                let admission = root.restart_admission.clone();
                let jump = root.search_jump_mode.fresh();
                // Passive Open never captures clipboard contents or a playback destination.
                let view = cx.new(|cx| PasteSequencesView::new(weak, admission, Some(native), None, loaded, jump, window, cx));
                root.paste_sequences = Some(view.clone());
                let popout = UtilityToolKey::parse(TOOL).ok().is_some_and(|key|
                    root.utility_presentations.preference(key) == Some(RememberedPresentation::Popout));
                if !popout {
                    root.raise_paste_sequences_workspace(window, cx);
                    view.update(cx, |view, cx| view.focus_host(window, cx));
                    cx.notify();
                    return;
                }
                let mount = view.update(cx, |view, cx| {
                    view.gesture_open = Some(GesturePasteOpen { receipt, source: source.clone(), focus_lease: lease,
                        _focus_guard: focus_guard, owner: cx.entity().entity_id(), mount: view.mount.clone(), previous: existing });
                    view.mount.clone()
                });
                let root_weak = cx.weak_entity();
                cx.spawn(async move |_, cx| {
                    let _ = root_weak.update(cx, |root, cx| {
                        if !mount.is_current() || !mount.matches(&view.read(cx).mount) || view.read(cx).rehosting { return; }
                        let current = root.paste_sequences_popup.is_none()
                            && root.paste_sequences.as_ref().is_some_and(|current| current.entity_id() == view.entity_id())
                            && source.host.update(cx, |_, window, app| {
                                let modal = window.has_active_dialog(app);
                                let view = view.read(app);
                                !view.busy() && !view.draft_blocked() && view.mounted(source.host.window_id(), false)
                                    && view.gesture_open.is_some() && view.gesture_source_current(root, window, app, modal)
                            }).unwrap_or(false);
                        if current {
                            view.update(cx, |view, cx| { view.rehosting = true; cx.notify(); });
                            root.start_hosted_rehost::<PasteSequencesView>(true, None, mount.clone(), None, Some(source), cx);
                        }
                        view.update(cx, |view, cx| {
                            if mount.is_current() && mount.matches(&view.mount) && !view.popout && (!current || !view.rehosting) {
                                view.rehosting = false;
                                view.rollback_gesture_open(cx);
                            }
                        });
                    });
                }).detach();
                cx.notify();
            });
            drop(permit);
        }).detach();
    }

    pub(in crate::gpui_frontend) fn dashboard_paste_state(&self, cx: &App) -> DashboardPasteState {
        let view = self.paste_sequences.as_ref().map(|view| {
            let view = view.read(cx);
            DashboardPasteViewState {
                open: view.open,
                suspended: view.suspended,
                blocked: view.busy() || view.rehosting || view.transfer.is_some()
                    || view.gesture_open.is_some() || view.draft_blocked(),
            }
        });
        DashboardPasteState::for_view(self.playback_shortcut_owner_current(), self.paste_sequences_popup.is_some(), view)
    }

    pub(in crate::gpui_frontend) fn present_dashboard_paste_sequences(
        &mut self, prepared: Option<(SequenceInvocationContext, Result<SequenceSnapshot, String>)>,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        match self.dashboard_paste_state(cx) {
            DashboardPasteState::Blocked => false,
            DashboardPasteState::Reuse => {
                if let Some(view) = self.paste_sequences.clone().filter(|view| view.read(cx).suspended) {
                    view.update(cx, |view, cx| { view.suspended = false; view.open = true; cx.notify(); });
                }
                if self.paste_sequences_popup.is_some() { self.reveal_paste_sequences_popup(cx); }
                else { self.raise_paste_sequences_workspace(window, cx); }
                true
            }
            DashboardPasteState::Create => {
                let Some((invocation, loaded)) = prepared else { return false; };
                let weak = cx.weak_entity();
                let admission = self.restart_admission.clone();
                let jump_controller = self.search_jump_mode.fresh();
                let native = self.native_window;
                let view = cx.new(|cx| PasteSequencesView::new(
                    weak, admission, native, Some(invocation), loaded, jump_controller, window, cx,
                ));
                self.paste_sequences = Some(view.clone());
                self.raise_paste_sequences_workspace(window, cx);
                if UtilityToolKey::parse(TOOL).ok().is_some_and(|key|
                    self.utility_presentations.preference(key) == Some(multi_launcher::settings::RememberedPresentation::Popout))
                {
                    let mount = view.read(cx).receipt();
                    let host = window.window_handle().window_id();
                    cx.defer(move |cx| {
                        view.update(cx, |view, cx| {
                            if view.mounted(host, false) && view.mount.matches(&mount) { view.request_rehost(true, cx); }
                        });
                    });
                }
                cx.notify();
                true
            }
        }
    }

    pub(super) fn open_paste_sequences(
        &mut self,
        source: ActivationSource,
        query: String,
        generation: u64,
        epoch: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.playback_shortcut_owner_current() { return; }
        if let Some(view) = self.paste_sequences.clone() {
            let (provisional, transferring) = {
                let view = view.read(cx);
                (view.gesture_open.is_some(), view.rehosting || view.transfer.is_some() || view.popout)
            };
            if provisional {
                if transferring { return; }
                view.update(cx, |view, cx| view.rollback_gesture_open(cx));
            }
        }
        if let Some(view) = self.paste_sequences.clone().filter(|view| view.read(cx).suspended) {
            view.update(cx, |view, cx| {
                view.suspended = false;
                view.open = true;
                cx.notify();
            });
        }
        if self
            .paste_sequences
            .as_ref()
            .is_some_and(|view| view.read(cx).open)
        {
            if self.paste_sequences_popup.is_some() {
                self.reveal_paste_sequences_popup(cx);
            } else {
                self.raise_paste_sequences_workspace(window, cx);
            }
            return;
        }
        if self
            .paste_sequences
            .as_ref()
            .is_some_and(|view| view.read(cx).busy())
        {
            self.launcher_search_error = Some(WAIT.into());
            cx.notify();
            return;
        }
        let Some(permit) = self.restart_admission.admit() else {
            return;
        };
        let sequence_path = self.app_data_root.path().join(PASTE_SEQUENCES_FILE);
        let visibility = self.root_visibility.clone();
        let visibility_revision = visibility.request_revision.load(Ordering::Acquire);
        let origin = visibility.snippet_origin.lock().ok().and_then(|value| {
            value
                .as_ref()
                .filter(|(issued, _)| *issued == visibility_revision)
                .map(|(_, window)| window.clone())
        });
        let native = self.native_window;
        cx.spawn_in(window, async move |root, cx| {
            let is_current = |root: &RootWindow, window: &Window, cx: &App| {
                !root.restart_admission.is_fenced()
                    && root.search_command_epoch == epoch
                    && root.launcher_results.generation == generation
                    && root.query.read(cx).value().as_str() == query
                    && root.native_window == native
                    && window.is_window_active()
                    && json_utility::native_host_current(
                        &visibility,
                        visibility_revision,
                        native,
                        false,
                    )
                    && native
                        .is_none_or(|native| current_foreground_identity() == Some(native.identity))
                    && !root.plugin_membership_uncertain
                    && !root
                        .plugin_membership_pending
                        .is_some_and(|plugin| plugin.id() == PROVIDER)
                    && !root.paste_sequences.as_ref().is_some_and(|view| {
                        let view = view.read(cx);
                        view.open || view.busy()
                    })
                    && opener(&query).is_some_and(|action| {
                        current_provider(
                            &query,
                            &action,
                            root.enabled_plugins.as_ref(),
                            root.enabled_capabilities.as_ref(),
                        )
                    })
            };
            if !root
                .update_in(cx, |root, window, cx| is_current(root, window, cx))
                .unwrap_or(false)
            {
                return;
            }
            // WinRT can dispatch window messages while reading. Keep the accepting
            // UI apartment, with all GPUI app and window leases released.
            let invocation =
                match capture_paste_open_invocation(source, origin) {
                    Ok(invocation) => invocation,
                    Err(error) => {
                        let _ = root.update_in(cx, |root, window, cx| {
                            if is_current(root, window, cx) {
                                root.launcher_search_error = Some(error);
                                cx.notify();
                            }
                        });
                        return;
                    }
                };
            let loaded = cx
                .background_executor()
                .spawn(async move {
                    SequenceStore::new(sequence_path)
                        .load()
                        .map_err(|error| error.to_string())
                })
                .await;
            let _ = root.update_in(cx, |root, window, cx| {
                if !is_current(root, window, cx) {
                    return;
                }
                let weak = cx.weak_entity();
                let admission = root.restart_admission.clone();
                let jump_controller = root.search_jump_mode.fresh();
                let view = cx.new(|cx| {
                    PasteSequencesView::new(weak, admission, native, Some(invocation), loaded, jump_controller, window, cx)
                });
                root.paste_sequences = Some(view.clone());
                root.raise_paste_sequences_workspace(window, cx);
                if UtilityToolKey::parse(TOOL).ok().is_some_and(|key| {
                    root.utility_presentations.preference(key)
                        == Some(multi_launcher::settings::RememberedPresentation::Popout)
                }) {
                    let mount = view.read(cx).receipt();
                    let host = window.window_handle().window_id();
                    cx.defer(move |cx| {
                        view.update(cx, |view, cx| {
                            if view.mounted(host, false) && view.mount.matches(&mount) {
                                view.request_rehost(true, cx);
                            }
                        });
                    });
                }
                cx.notify();
            });
            drop(permit);
        })
        .detach();
    }
}

#[derive(Clone, Copy)]
enum EditorIntent {
    PlaybackSettings,
    New,
    Select(SequenceId, u64),
    Mode(PlaybackMode),
    Add,
    Pick(source_picker::SourceKind),
    ChooseStep(u64),
    Move(isize),
    RemoveStep(u64),
    RemoveSelected(u64),
    AskRemove(SequenceId),
    Keep,
    ConfirmRemove(SequenceId),
    Preview,
    RunOnce,
    Run,
    Save,
    Cancel,
    Rehost,
    Start,
    Next,
    CancelRun,
    CancelReadyRun,
}

impl EditorIntent {
    fn selected(self, mode: PlaybackMode, step: Option<u64>) -> bool {
        match self {
            Self::Mode(candidate) => mode == candidate,
            Self::ChooseStep(key) => step == Some(key),
            _ => false,
        }
    }
}

fn mode_help(mode: PlaybackMode) -> &'static str {
    match mode {
        PlaybackMode::Automatic => "Each step pastes into the current eligible application after the delay.",
        PlaybackMode::ManualAdvance => "Next pastes into the current eligible application. The delay sets the minimum time between steps.",
        PlaybackMode::PasteToAdvance => "Press Ctrl+V once per step. Wait for the paste to finish and release V before pressing again. The last item stays on the clipboard. The next Ctrl+V pastes normally. This mode ignores the stored delay.",
    }
}

impl PasteSequencesView {
    fn rehost_blocked(&self) -> bool {
        self.prompt.is_some() || self.preview.preparing()
            || self.picker.as_ref().is_some_and(picker_view::PickerView::pending)
    }

    fn draft_blocked(&self) -> bool {
        self.picker.is_some() || self.prompt.is_some() || self.preview.preparing()
    }

    fn intent_blocked(&self, intent: EditorIntent, cx: &App) -> bool {
        match intent {
            EditorIntent::Rehost => self.rehost_blocked(),
            EditorIntent::Pick(_) => self.prompt.is_some() || self.preview.preparing(),
            EditorIntent::Cancel => self.prompt.is_some() || self.root.upgrade()
                .is_some_and(|root| root.read(cx).paste_playback.blocks_editor_cancel()),
            _ => self.draft_blocked(),
        }
    }

    fn cancel_scope(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.close_picker(window, cx) {
            return;
        }
        if self.preview.preparing() {
            self.preview.clear();
        } else if self.remove_confirmation.take().is_none() {
            self.close(window, cx);
        }
        cx.notify();
    }

    pub(super) fn handle_escape(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
        held: bool,
    ) -> bool {
        if !self.live(&self.mount, window)
            || !self.owns_focus(window, cx)
            || window.has_active_dialog(cx)
        {
            return false;
        }
        window.prevent_default();
        if !held {
            self.cancel_scope(window, cx);
        }
        true
    }

    fn apply_intent(&mut self, intent: EditorIntent, window: &mut Window, cx: &mut Context<Self>) {
        if self.intent_blocked(intent, cx) {
            return;
        }
        self.jump_scope = None;
        self.jump.controller.retire();
        *self.jump.frame.borrow_mut() = None;
        match intent {
            EditorIntent::PlaybackSettings => self.open_playback_settings(window, cx),
            EditorIntent::New => {
                self.draft =
                    DraftEditor::new(SequenceDraft::new("New sequence", vec![]), window, cx);
                self.preview.clear();
                self.watch_draft_inputs(cx);
                self.last_editor_focus = None;
                self.restore_focus = None;
                self.remove_confirmation = None;
                self.draft.name.focus_handle(cx).focus(window, cx);
            }
            EditorIntent::Select(id, revision) => self.select(id, revision, window, cx),
            EditorIntent::Mode(mode) if self.draft.source.mode != mode => {
                let delay = self.draft.delay.read(cx).value();
                match set_playback_mode(&mut self.draft.source, mode, delay.as_str()) {
                    Ok(()) => self.preview.clear(),
                    Err(message) => {
                        self.preview = preview::DraftPreview::Error(message);
                        self.draft.delay.focus_handle(cx).focus(window, cx);
                    }
                }
            }
            EditorIntent::Mode(_) => {}
            EditorIntent::Add if self.draft.steps.len() < MAX_STEPS_PER_SEQUENCE => {
                self.draft.add_step(
                    Step::LiteralText {
                        text: String::new(),
                    },
                    window,
                    cx,
                );
                if let Some((_, StepEditor::Literal(field))) = self.draft.steps.last() {
                    field.focus_handle(cx).focus(window, cx);
                }
                self.preview.clear();
                self.watch_draft_inputs(cx);
            }
            EditorIntent::Add => {}
            EditorIntent::Pick(kind) => self.open_picker(kind, window, cx),
            EditorIntent::ChooseStep(id) if self.draft.index(id).is_some() => {
                self.draft.selected = Some(id)
            }
            EditorIntent::ChooseStep(_) => {}
            EditorIntent::Move(offset) => {
                if self.draft.move_selected(offset) {
                    self.preview.clear();
                }
            }
            EditorIntent::RemoveStep(id) | EditorIntent::RemoveSelected(id) if self.draft.index(id).is_some() => {
                self.draft.remove(id);
                self.preview.clear();
                self.watch_draft_inputs(cx);
            }
            EditorIntent::RemoveStep(_) | EditorIntent::RemoveSelected(_) => {}
            EditorIntent::AskRemove(id) if self.draft.source.id == Some(id) => {
                self.remove_confirmation = self.snapshot.as_ref().and_then(|snapshot| {
                    let sequence = snapshot.sequence(id)?;
                    Some(Arc::new(RemoveConfirmation {
                        id,
                        revision: snapshot.revision(),
                        binding: sequence.hotkey.clone(),
                        mount: self.receipt(),
                    }))
                });
            }
            EditorIntent::AskRemove(_) => {}
            EditorIntent::Keep => self.remove_confirmation = None,
            EditorIntent::ConfirmRemove(id) => {
                let current = self.remove_confirmation.as_ref().is_some_and(|confirmation| {
                    confirmation.id == id && self.draft.source.id == Some(id)
                        && self.live(&confirmation.mount, window)
                        && self.snapshot.as_ref().is_some_and(|snapshot| confirmation.matches_snapshot(snapshot))
                });
                if current {
                    self.commit(Some(id), cx);
                } else {
                    self.remove_confirmation = None;
                    self.status = Some("The saved sequence changed before removal. Review it and try again.".into());
                }
            }
            EditorIntent::Preview => self.prepare_current(preview::PrepareIntent::Preview, window, cx),
            EditorIntent::RunOnce | EditorIntent::Run => {
                if let Some(generation) = self.ready_run_generation(cx) {
                    let prepare = if matches!(intent, EditorIntent::RunOnce) {
                        preview::PrepareIntent::RunOnce(generation)
                    } else {
                        preview::PrepareIntent::Run(generation)
                    };
                    self.prepare_current(prepare, window, cx);
                }
            }
            EditorIntent::Save => self.commit(None, cx),
            EditorIntent::Cancel => {
                self.control_playback(runtime::Control::Cancel, cx);
                self.close(window, cx);
            }
            EditorIntent::Start => self.start_playback(window, cx),
            EditorIntent::Next => self.control_playback(runtime::Control::Next, cx),
            EditorIntent::CancelRun => self.control_playback(runtime::Control::Cancel, cx),
            // The button must supply the exact prepared playback it displayed.
            EditorIntent::CancelReadyRun => return,
            EditorIntent::Rehost => {
                self.restore_focus = window.focused(cx).filter(|focus| {
                    self.draft.name.focus_handle(cx) == *focus
                        || self.draft.start_chord.focus_handle(cx) == *focus
                        || self.draft.delay.focus_handle(cx) == *focus
                        || self.picker.as_ref().is_some_and(|picker| picker.query.focus_handle(cx) == *focus)
                        || self.draft.steps.iter().any(|(_, step)| matches!(step, StepEditor::Literal(field) if field.focus_handle(cx) == *focus))
                }).or_else(|| self.last_editor_focus.clone());
                self.request_rehost(!self.popout, cx);
            }
        }
        cx.notify();
    }

    #[inline(never)]
    fn button(
        &self,
        id: impl Into<ElementId>,
        label: impl Into<SharedString>,
        disabled: bool,
        intent: EditorIntent,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let receipt = self.receipt();
        let draft = self.draft.name.entity_id();
        let run = matches!(intent, EditorIntent::Next | EditorIntent::CancelRun | EditorIntent::CancelReadyRun | EditorIntent::RunOnce | EditorIntent::Run)
            .then(|| self.playback_generation(cx));
        let ready = match (&self.preview, intent) {
            (preview::DraftPreview::Ready { identity, .. }, EditorIntent::Start | EditorIntent::CancelReadyRun) =>
                Some(identity.clone()),
            _ => None,
        };
        let confirmation = matches!(intent, EditorIntent::ConfirmRemove(_) | EditorIntent::Keep)
            .then(|| self.remove_confirmation.clone()).flatten();
        let disabled = disabled || self.busy() || self.rehosting || self.intent_blocked(intent, cx);
        let label: SharedString = label.into();
        let target = jump::button_target(intent);
        let focus = target.map(|(name, _)| self.jump_button_focus(name, cx));
        let button = Button::new(id)
            .label(label.clone())
            .selected(intent.selected(self.draft.source.mode, self.draft.selected))
            .tab_stop(true)
            .when_some(focus.clone(), |button, focus| button.track_focus(&focus))
            .disabled(disabled)
            .on_click(cx.listener(move |view, _, window, cx| {
                if view.live(&receipt, window) && view.draft.name.entity_id() == draft
                    && run.is_none_or(|run| view.playback_generation(cx) == run)
                    && ready.as_ref().is_none_or(|ready| runtime::same_ready(&view.preview, ready))
                    && confirmation.as_ref().is_none_or(|shown| RemoveConfirmation::is_shown(shown, view.remove_confirmation.as_ref()))
                {
                    if matches!(intent, EditorIntent::CancelReadyRun) {
                        if let (Some(ready), Some(Some(generation))) = (&ready, run) {
                            view.cancel_ready_playback(ready, generation, window, cx);
                        }
                    } else {
                        view.apply_intent(intent, window, cx);
                    }
                }
            }));
        if let (Some((name, order)), Some(focus)) = (target, focus) {
            self.jump_wrap(button, name.into(), &label.to_string(),
                multi_launcher::launcher::jump_mode::TargetKind::Button, order, focus, !disabled, cx)
        } else {
            button.into_any_element()
        }
    }

    #[inline(never)]
    fn catalog(&self, cx: &mut Context<Self>) -> AnyElement {
        let catalog = self
            .snapshot
            .as_ref()
            .map(SequenceSnapshot::saved_sequence_catalog);
        let saved_id = self.draft.source.id;
        let new = self.button(
            "paste-new",
            "New",
            self.snapshot.is_none(),
            EditorIntent::New,
            cx,
        );
        let mut header = div()
            .flex()
            .items_center()
            .gap_2()
            .child(Label::new("Saved sequences"))
            .child(self.button("paste-playback-settings", "Playback Settings", self.suspended,
                EditorIntent::PlaybackSettings, cx))
            .child(new);
        if let Some(id) = saved_id {
            let protected = self
                .snapshot
                .as_ref()
                .and_then(|s| s.sequence(id))
                .is_none_or(|s| !cfg!(windows) && s.hotkey.is_some());
            header = header.child(self.button(
                "paste-remove-saved",
                "Remove Saved",
                protected,
                EditorIntent::AskRemove(id),
                cx,
            ));
        }
        let mut rows = div()
            .id("paste-saved-rows")
            .flex()
            .flex_col()
            .items_start()
            .max_h(px(118.0))
            .overflow_y_scroll();
        if let Some(catalog) = catalog {
            if catalog.sequences.is_empty() {
                rows = rows.child(Label::new("No saved sequences yet."));
            }
            for (index, row) in catalog.sequences.into_iter().enumerate() {
                let description = format!("{}  ·  {} steps", row.name, row.step_count);
                let receipt = self.receipt();
                let id = row.id;
                let revision = catalog.revision;
                let name = jump::saved_target(id);
                let focus = self.jump_button_focus(&name, cx);
                let disabled = self.busy() || self.rehosting;
                let button = Button::new(("paste-saved", id.get() as usize))
                        .label(description.clone())
                        .tab_stop(true)
                        .track_focus(&focus)
                        .selected(saved_id == Some(id))
                        .disabled(disabled)
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if view.live(&receipt, window) {
                                view.apply_intent(EditorIntent::Select(id, revision), window, cx);
                            }
                        }));
                rows = rows.child(self.jump_wrap(button, name, &description,
                    multi_launcher::launcher::jump_mode::TargetKind::Button, 100 + index as u64,
                    focus, !disabled, cx));
            }
        }
        let mut group = div()
            .flex()
            .flex_col()
            .gap_1()
            .child(header.into_any_element())
            .child(rows.into_any_element());
        if let Some(confirmation) = &self.remove_confirmation
            && let Some(sequence) = self.snapshot.as_ref()
                .filter(|snapshot| confirmation.matches_snapshot(snapshot))
                .and_then(|snapshot| snapshot.sequence(confirmation.id))
        {
            let confirm = self.button(
                "paste-confirm-remove",
                "Confirm Remove",
                false,
                EditorIntent::ConfirmRemove(confirmation.id),
                cx,
            );
            let keep = self.button("paste-keep", "Keep", false, EditorIntent::Keep, cx);
            group = group.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new(format!("Remove saved sequence '{}'?", sequence.name)))
                    .child(confirm)
                    .child(keep)
                    .into_any_element(),
            );
        }
        group.into_any_element()
    }

    #[inline(never)]
    fn fields(&self, cx: &mut Context<Self>) -> AnyElement {
        let locked = self.busy() || self.rehosting || self.snapshot.is_none() || self.draft_blocked();
        let mut modes = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_1()
            .child(Label::new("Playback"));
        for (id, label, mode) in [
            ("paste-mode-auto", "Automatic", PlaybackMode::Automatic),
            (
                "paste-mode-manual",
                "Manual advance",
                PlaybackMode::ManualAdvance,
            ),
            (
                "paste-mode-paste",
                "Paste-to-Advance (Ctrl+V)",
                PlaybackMode::PasteToAdvance,
            ),
        ] {
            modes = modes.child(self.button(id, label, locked, EditorIntent::Mode(mode), cx));
        }
        let name = Input::new(&self.draft.name)
            .aria_label("Name")
            .readonly(locked);
        let name = self.jump_wrap(name, "name".into(), "Name",
            multi_launcher::launcher::jump_mode::TargetKind::TextEntry, 1_000_000,
            self.draft.name.focus_handle(cx), !locked, cx);
        let hotkey = self.jump_wrap(
            Input::new(&self.draft.start_chord)
                .aria_label("Optional start hotkey")
                .readonly(locked || !cfg!(windows)),
            "start-hotkey".into(), "Optional start hotkey",
            multi_launcher::launcher::jump_mode::TargetKind::TextEntry, 1_000_001,
            self.draft.start_chord.focus_handle(cx), !locked && cfg!(windows), cx);
        let delay = Input::new(&self.draft.delay)
            .aria_label("Delay between steps")
            .readonly(locked || self.draft.source.mode == PlaybackMode::PasteToAdvance)
            .into_any_element();
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Name"))
                    .child(div().w(px(280.0)).child(name))
                    .into_any_element(),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Optional start hotkey"))
                    .child(div().w(px(180.0)).child(hotkey))
                    .into_any_element(),
            )
            .child(Label::new("Uses the application's existing chord syntax"))
            .child(modes.into_any_element())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(Label::new("Delay between steps"))
                    .child(div().w(px(100.0)).child(delay))
                    .child(Label::new("ms"))
                    .into_any_element(),
            )
            .child(Label::new(mode_help(self.draft.source.mode)).text_sm())
            .into_any_element()
    }

    #[inline(never)]
    fn step_tools(&self, cx: &mut Context<Self>) -> AnyElement {
        let index = self.draft.selected.and_then(|key| self.draft.index(key));
        let unavailable = self.snapshot.is_none();
        let cannot_add = unavailable || self.draft.steps.len() >= MAX_STEPS_PER_SEQUENCE;
        let snippet = self.button(
            "paste-add-snippet", "Add Snippet", cannot_add,
            EditorIntent::Pick(source_picker::SourceKind::Snippet), cx,
        );
        let history = self.button(
            "paste-add-history", "Add Clipboard Item", cannot_add,
            EditorIntent::Pick(source_picker::SourceKind::History), cx,
        );
        let add = self.button(
            "paste-add-text",
            "Add Temporary Text",
            unavailable || self.draft.steps.len() >= MAX_STEPS_PER_SEQUENCE,
            EditorIntent::Add,
            cx,
        );
        let up = self.button(
            "paste-move-up",
            "Move Up",
            unavailable || index.is_none_or(|i| i == 0),
            EditorIntent::Move(-1),
            cx,
        );
        let down = self.button(
            "paste-move-down",
            "Move Down",
            unavailable || index.is_none_or(|i| i + 1 == self.draft.steps.len()),
            EditorIntent::Move(1),
            cx,
        );
        let mut row = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .child(snippet)
            .child(history)
            .child(add)
            .child(up)
            .child(down);
        if let Some(key) = self.draft.selected {
            row = row.child(self.button(
                "paste-remove-step",
                "Remove",
                unavailable,
                EditorIntent::RemoveSelected(key),
                cx,
            ));
        }
        row.into_any_element()
    }

    #[inline(never)]
    fn step_row(
        &self,
        index: usize,
        id: u64,
        editor: &StepEditor,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (kind, field) = match editor {
            StepEditor::Literal(field) => (
                "Temporary text · saved sequences store this text in plaintext".to_owned(),
                Some(
                    Textarea::new(field)
                        .aria_label(format!("Step {} temporary text", index + 1))
                        .readonly(self.busy() || self.rehosting || self.draft_blocked())
                        .into_any_element(),
                ),
            ),
            StepEditor::Reference(Step::SnippetRef { alias }) => (format!("Snippet · {alias}"), None),
            StepEditor::Reference(_) => ("Clipboard history item · payload is not stored; the history reference can expire".to_owned(), None),
        };
        let choice = self.button(
            ("paste-step-select", id as usize),
            format!("{}.", index + 1),
            false,
            EditorIntent::ChooseStep(id),
            cx,
        );
        let remove = self.button(
            ("paste-step-remove", id as usize),
            "Remove",
            false,
            EditorIntent::RemoveStep(id),
            cx,
        );
        let row = div()
            .id(("paste-step", id as usize))
            .flex()
            .flex_col()
            .flex_shrink_0()
            .gap_1()
            .p_1()
            .border_1()
            .border_color(cx.theme().border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .flex_wrap()
                    .gap_2()
                    .child(choice)
                    .child(Label::new(kind))
                    .child(remove)
                    .into_any_element(),
            )
            .children(field);
        #[cfg(debug_assertions)]
        let row = row.debug_selector(move || format!("paste-step-{id}"));
        row.into_any_element()
    }

    #[inline(never)]
    fn steps(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows = vec![Label::new("Ordered steps").into_any_element()];
        for (index, (id, step)) in self.draft.steps.iter().enumerate() {
            rows.push(self.step_row(index, *id, step, cx));
        }
        if self.draft.steps.is_empty() {
            rows.push(Label::new("Add at least one step.").into_any_element());
        }
        rows
    }

    #[inline(never)]
    fn footer(&self, cx: &mut Context<Self>) -> AnyElement {
        let preview = self.button(
            "paste-preview",
            "Preview",
            self.draft.steps.is_empty(),
            EditorIntent::Preview,
            cx,
        );
        let save = self.button(
            "paste-save",
            "Save",
            self.snapshot.is_none(),
            EditorIntent::Save,
            cx,
        );
        let run_disabled = self.draft.steps.is_empty() || self.ready_run_generation(cx).is_none();
        let run_once = self.button("paste-run-once", "Run Once", run_disabled, EditorIntent::RunOnce, cx);
        let run = self.button("paste-run", "Run", run_disabled, EditorIntent::Run, cx);
        let (can_start, can_next, can_cancel, ready_cancel, run_status) = self.playback_controls(cx);
        let named_preparing = self.root.upgrade().is_some_and(|root| {
            root.read(cx).named_paste.as_ref().is_some_and(named_run::NamedRun::preparing_in_editor)
        });
        let start = self.button("paste-start", "Start", !can_start, EditorIntent::Start, cx);
        let next = self.button("paste-next", "Next", !can_next, EditorIntent::Next, cx);
        let cancel_run = self.button("paste-cancel-run", "Cancel Run", !can_cancel && !ready_cancel,
            if ready_cancel { EditorIntent::CancelReadyRun } else { EditorIntent::CancelRun }, cx);
        let cancel = self.button(
            "paste-cancel-editor",
            "Cancel Editor",
            false,
            EditorIntent::Cancel,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .gap_1()
            .flex_shrink_0()
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(preview)
                    .child(run_once)
                    .child(run)
                    .child(save)
                    .into_any_element(),
            )
            .child(div().flex().gap_1().child(start).child(next).child(cancel_run).child(cancel).into_any_element())
            .child(Label::new(if self.prompt.is_some() || named_preparing {
                "Run status: Preparing steps and prompts".to_owned()
            } else {
                run_status
            }))
            .children(self.root.upgrade().map(|root| {
                Label::new(root.read(cx).paste_playback.cancellation_help()).text_sm()
            }))
            .children(self.root.upgrade().and_then(|root| root.read(cx).named_paste.as_ref()
                .and_then(named_run::NamedRun::attribution)).map(Label::new))
            .children(self.preview.error().map(|message| Label::new(message.to_owned())))
            .children(
                self.status
                    .as_ref()
                    .map(|message| Label::new(message.clone())),
            )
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
            .into_any_element()
    }
}

impl Render for PasteSequencesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.mounted(window.window_handle().window_id(), self.popout)
            || self.editor_host != window.window_handle().window_id()
        {
            return Empty.into_any_element();
        }
        if std::mem::take(&mut self.reset_after_removal) {
            // Replacing the draft also replaces its focused input. Preserve
            // editor focus only while this exact host still owns foreground.
            let native = if self.popout {
                self.native
            } else {
                self.root.upgrade().and_then(|root| root.read(cx).native_window)
            };
            let restore_editor_focus = self.focus.contains_focused(window, cx)
                && window.is_window_active()
                && !window.has_active_dialog(cx)
                && native.is_some_and(|native| current_foreground_identity() == Some(native.identity));
            self.draft = DraftEditor::new(SequenceDraft::new("New sequence", vec![]), window, cx);
            self.watch_draft_inputs(cx);
            self.last_editor_focus = None;
            self.restore_focus = None;
            if restore_editor_focus {
                self.draft.name.focus_handle(cx).focus(window, cx);
            }
        }
        if std::mem::take(&mut self.restore_start_chord_after_save) {
            let chord = self.draft.source.hotkey.as_ref().map_or("", HotkeyChord::as_str);
            self.draft.start_chord.update(cx, |input, cx| {
                if input.value().as_str() != chord {
                    input.set_value(chord, window, cx);
                }
            });
        }
        if let Some(focus) = window.focused(cx) {
            if self.draft.name.focus_handle(cx) == focus || self.draft.delay.focus_handle(cx) == focus
                || self.draft.start_chord.focus_handle(cx) == focus
                || self.picker.as_ref().is_some_and(|picker| picker.query.focus_handle(cx) == focus)
                || self.draft.steps.iter().any(|(_, step)| matches!(step, StepEditor::Literal(field) if field.focus_handle(cx) == focus))
            {
                self.last_editor_focus = Some(focus);
            }
        }
        let scope = jump::Scope::new(self);
        if self.jump_scope != Some(scope) {
            self.jump.controller.retire();
            // A previous paint may still publish after this render. Give each
            // scope its own frame slot while retaining the held-key latch.
            let replacement = scoped_jump::ScopedJump::new("paste-sequences", self.jump.controller.fresh());
            let previous = std::mem::replace(&mut self.jump, replacement);
            self.jump.controller = previous.controller;
            self.jump_scope = Some(scope);
        }
        self.jump_draft = if scope.allows("new-sequence") || scope.allows("confirm-remove") || scope.allows("picker-cancel") {
            self.jump.begin()
        } else { None };
        let publisher = self.jump_draft.clone().map(|draft| {
            let mount = self.receipt();
            let host = self.host.window_id();
            self.jump.publish(draft, cx, move |view, frame, window, cx, changed| {
                if !mount.is_current() || !view.mount.matches(&mount)
                    || host != window.window_handle().window_id()
                    || view.jump_scope != Some(scope) || jump::Scope::new(view) != scope
                { return; }
                if !view.owns_focus(window, cx) || !window.is_window_active() {
                    if view.jump.controller.retire() { cx.notify(); }
                    return;
                }
                let retired = view.jump.controller.reconcile_frame(Some(frame));
                if retired || (changed && view.jump.controller.is_active() && frame.matches_active_session) {
                    cx.notify();
                }
            })
        });
        let receipt = self.receipt();
        let rehost = self.button(
            "paste-rehost",
            if self.popout { "Dock" } else { "Pop Out" },
            false,
            EditorIntent::Rehost,
            cx,
        );
        // The picker follows the header as the outer scroller's second child.
        if !self.rehosting
            && let Some(picker) = self.picker.as_mut()
            && std::mem::take(&mut picker.needs_reveal)
        {
            self.outer_scroll.scroll_to_item(1);
        }
        if !self.rehosting
            && let Some(child) = self.draft.take_reveal_child(self.picker.is_some())
        {
            self.outer_scroll.scroll_to_item(child);
        }
        let header = div()
            .flex().flex_col().gap_2()
            .child(self.catalog(cx))
            .children(self.preview_context_label())
            .child(self.fields(cx))
            .child(self.step_tools(cx))
            .into_any_element();
        let scroll = div()
            .id("paste-editor-scroll")
            .flex()
            .flex_col()
            .min_h(px(0.0))
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.outer_scroll)
            .gap_2()
            .child(header)
            .children(self.picker_body(cx))
            .children(self.steps(cx))
            .children(self.preview_body(cx));
        #[cfg(debug_assertions)]
        let scroll = scroll.debug_selector(|| "paste-editor-scroll".into());
        let scroll = scroll.into_any_element();
        let footer = self.footer(cx);
        div()
            .id("paste-sequences-editor")
            .key_context("PasteSequencesPane")
            .track_focus(&self.focus)
            .size_full()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape"
                    && event.keystroke.modifiers == Modifiers::default()
                    && receipt.is_current()
                    && view.mount.matches(&receipt)
                    && view.handle_escape(window, cx, event.is_held)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            }))
            .child(
                div()
                    .flex()
                    .flex_shrink_0()
                    .child(rehost)
                    .into_any_element(),
            )
            .child(scroll)
            .child(footer)
            .children(publisher)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn dashboard_paste_captures_only_when_a_new_editor_can_open() {
        use super::{DashboardPasteState as State, DashboardPasteViewState as View};
        let view = |open, suspended, blocked| Some(View { open, suspended, blocked });
        assert_eq!(State::for_view(true, false, None), State::Create);
        assert_eq!(State::for_view(true, false, view(false, false, false)), State::Create);
        assert_eq!(State::for_view(true, false, view(true, false, false)), State::Reuse);
        assert_eq!(State::for_view(true, true, view(false, true, false)), State::Reuse);
        assert_eq!(State::for_view(true, true, None), State::Blocked);
        assert_eq!(State::for_view(true, false, view(true, false, true)), State::Blocked);
        assert_eq!(State::for_view(false, false, None), State::Blocked);
    }

    #[test]
    fn paste_step_reveal_resolves_the_selected_id_after_reordering() {
        use super::step_reveal_child;
        let mut steps = vec![(11, ()), (12, ()), (13, ())];
        assert_eq!(step_reveal_child(&steps, Some(13), Some(13), false), Some(4));
        steps.swap(1, 2);
        assert_eq!(step_reveal_child(&steps, Some(13), Some(13), false), Some(3));
        assert_eq!(step_reveal_child(&steps, Some(13), Some(13), true), Some(4));
        assert_eq!(step_reveal_child(&steps, Some(12), Some(13), false), None);
        steps.remove(1);
        assert_eq!(step_reveal_child(&steps, Some(13), Some(13), false), None);
        assert_eq!(step_reveal_child(&steps, Some(12), None, false), None);
    }

    #[cfg(debug_assertions)]
    #[test]
    fn paste_step_move_reveals_the_rendered_row_in_the_editor_viewport() {
        use super::*;
        let mut app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        app.update(|cx| appearance::apply_saved_theme(&Default::default(),
            multi_launcher::gui::theme::SystemAppearance::Dark, cx));
        let handle = app.open_window(size(px(700.), px(550.)), |window, cx| {
            PasteSequencesView::new(WeakEntity::new_invalid(), Arc::new(RestartAdmission::default()),
                None, None, Err("Fixture".into()), JumpModeController::new(false, Default::default(), Default::default()), window, cx)
        });
        handle.update(&mut app, |view, window, cx| {
            let steps = (0..35).map(|i| Step::SnippetRef { alias: format!("Snippet {i}") }).collect();
            view.draft = DraftEditor::new(SequenceDraft::new("Fixture", steps), window, cx);
            view.watch_draft_inputs(cx);
            view.draft.selected = Some(30);
            view.apply_intent(EditorIntent::Move(-1), window, cx);
            assert_eq!(view.draft.index(30), Some(28));
            assert_eq!(view.draft.reveal_step, Some(30));
        }).unwrap();
        let mut visual = gpui_test::VisualTestContext::from_window(handle.into(), &app);
        visual.update(|window, cx| { window.draw(cx).clear(cx); });
        visual.update(|window, cx| { window.draw(cx).clear(cx); });
        let viewport = visual.debug_bounds("paste-editor-scroll").expect("editor viewport");
        let row = visual.debug_bounds("paste-step-30").expect("moved step");
        assert!(row.top() >= viewport.top() && row.bottom() <= viewport.bottom());
    }

    #[test]
    fn paste_authoring_rejects_invalid_delay_before_locking_the_field() {
        use super::{PlaybackMode, parse_delay_ms, set_playback_mode};
        for mode in [PlaybackMode::Automatic, PlaybackMode::ManualAdvance] {
            let mut draft = SequenceDraft::new("Test", vec![]);
            draft.mode = mode;
            draft.delay_ms = 250;
            let original = draft.clone();
            for delay in ["", "  ", "abc", "1.5", "-1", "60001", "4294967296"] {
                let error = set_playback_mode(&mut draft, PlaybackMode::PasteToAdvance, delay)
                    .expect_err("an invalid delay must stay editable");
                assert_eq!(parse_delay_ms(delay), Err(error.clone()));
                assert!(error.contains("0 to 60000 ms"));
                assert_eq!(draft, original);
            }
        }
    }

    #[test]
    fn paste_authoring_retains_edited_delay_across_paste_to_advance() {
        use super::{PlaybackMode, parse_delay_ms, set_playback_mode};
        for (text, expected) in [("0", 0), (" 00127 ", 127), ("60000", 60_000)] {
            let mut draft = SequenceDraft::new("Test", vec![]);
            draft.mode = PlaybackMode::Automatic;
            draft.delay_ms = 250;
            for mode in [PlaybackMode::PasteToAdvance, PlaybackMode::ManualAdvance, PlaybackMode::Automatic] {
                set_playback_mode(&mut draft, mode, text).unwrap();
                assert_eq!(draft.mode, mode);
                assert_eq!(draft.delay_ms, expected);
                assert_eq!(parse_delay_ms(text), Ok(expected));
            }
        }
    }

    #[test]
    fn paste_authoring_mode_jump_and_step_selection_follow_the_draft() {
        use super::{EditorIntent, PlaybackMode, jump::button_target};
        let modes = [
            (PlaybackMode::Automatic, "mode-automatic"),
            (PlaybackMode::ManualAdvance, "mode-manual"),
            (PlaybackMode::PasteToAdvance, "mode-paste-to-advance"),
        ];
        for (mode, name) in modes {
            let intent = EditorIntent::Mode(mode);
            assert_eq!(button_target(intent).map(|target| target.0), Some(name));
            for (current, _) in modes {
                assert_eq!(intent.selected(current, Some(7)), current == mode);
            }
            assert!(EditorIntent::ChooseStep(7).selected(mode, Some(7)));
            assert!(!EditorIntent::ChooseStep(1).selected(mode, Some(7)));
            assert!(!EditorIntent::ChooseStep(7).selected(mode, None));
            assert!(!EditorIntent::RemoveStep(7).selected(mode, Some(7)));
        }
    }

    #[test]
    fn directory_sequence_rejects_stale_missing_and_dirty_drafts() {
        use super::{check_directory_sequence, SequenceDraft};
        use multi_launcher::paste_sequence::{SequenceId, SequenceStore, Step};
        let dir = tempfile::tempdir().unwrap();
        let store = SequenceStore::new(dir.path().join("sequences.json"));
        let mut snapshot = store.load().unwrap();
        let id = snapshot.upsert(SequenceDraft::new("Saved", vec![Step::LiteralText { text: "fixture".into() }])).unwrap();
        let draft = SequenceDraft::from_sequence(snapshot.sequence(id).unwrap());
        let revision = snapshot.revision();
        assert!(check_directory_sequence(&snapshot, &draft, id, revision).is_ok());
        assert!(check_directory_sequence(&snapshot, &draft, id, revision + 1).is_err());
        assert!(check_directory_sequence(&snapshot, &draft, SequenceId::from_raw(id.get() + 1).unwrap(), revision).is_err());
        let mut dirty = draft;
        dirty.name.push_str(" changed");
        assert!(check_directory_sequence(&snapshot, &dirty, id, revision).is_err());
    }
    #[test]
    fn bound_saved_remove_confirmation_is_retired_by_keep_or_revision_change() {
        use super::{HotkeyChord, RemoveConfirmation, utility_mount::MountOwner};
        use std::sync::Arc;
        let directory = tempfile::tempdir().unwrap();
        let store = SequenceStore::new(directory.path().join(PASTE_SEQUENCES_FILE));
        let mut snapshot = store.load().unwrap();
        let mut draft = SequenceDraft::new("Bound", vec![Step::LiteralText { text: "fixture".into() }]);
        draft.hotkey = Some(HotkeyChord::new("F13").unwrap());
        let id = snapshot.upsert(draft).unwrap();
        store.commit(&mut snapshot).unwrap();
        let owner = MountOwner::default();
        let confirmation = Arc::new(RemoveConfirmation {
            id, revision: snapshot.revision(), binding: snapshot.sequence(id).unwrap().hotkey.clone(), mount: owner.attach(),
        });
        assert!(confirmation.matches_snapshot(&snapshot));
        assert!(RemoveConfirmation::is_shown(&confirmation, Some(&confirmation)));
        assert!(!RemoveConfirmation::is_shown(&confirmation, None));
        let mut renamed = SequenceDraft::from_sequence(snapshot.sequence(id).unwrap());
        renamed.name = "Edited".into();
        snapshot.upsert(renamed).unwrap();
        store.commit(&mut snapshot).unwrap();
        assert!(!confirmation.matches_snapshot(&snapshot));
        assert!(confirmation.mount.is_current());
        owner.retire();
        assert!(!confirmation.mount.is_current());
    }

    #[test]
    fn saved_start_binding_input_distinguishes_unchanged_clear_and_invalid() {
        use super::{HotkeyChord, StartBindingEdit, start_binding_edit};
        let old = HotkeyChord::new("Ctrl+F13").unwrap();
        assert!(matches!(start_binding_edit(Some(&old), "  Ctrl+F13 "), StartBindingEdit::Keep));
        assert!(matches!(start_binding_edit(Some(&old), "   "), StartBindingEdit::Set(None)));
        assert!(matches!(start_binding_edit(None, " "), StartBindingEdit::Keep));
        assert!(matches!(start_binding_edit(Some(&old), "NotAPlaybackChord"), StartBindingEdit::Invalid));
    }

    #[test]
    fn queued_paste_focus_return_rejects_reopened_settings() {
        let settings_entry = super::settings_host::EntryEpoch::default();
        settings_entry.advance();
        let queued_return = settings_entry.receipt();
        let native_worker = queued_return.clone();
        assert!(native_worker.is_current());
        settings_entry.advance();
        assert!(!native_worker.is_current());
        assert!(!queued_return.is_current());
        assert!(settings_entry.receipt().is_current());
    }

    #[test]
    fn playback_settings_entry_requires_the_live_focused_foreground_editor() {
        use super::playback_settings_entry_allowed as allowed;
        assert!(allowed(true, true, true, false));
        assert!(!allowed(false, true, true, false));
        assert!(!allowed(true, false, true, false));
        assert!(!allowed(true, true, false, false));
        assert!(!allowed(true, true, true, true));
    }

    use super::{
        AuthoringChange, OpenPlugin, PROVIDER, current_provider, opener, prepare_authoring_change,
    };
    use multi_launcher::paste_sequence::{
        PASTE_SEQUENCES_FILE, SequenceDraft, SequenceStore, Step,
    };
    use std::collections::{HashMap, HashSet};

    #[test]
    fn paste_authoring_open_routes_exclude_named_runs_and_forged_actions() {
        use multi_launcher::plugin::{Plugin, search_filtered_plugins_with_origin};
        let search = |query, enabled, capabilities| {
            search_filtered_plugins_with_origin(
                [&OpenPlugin as &dyn Plugin],
                query,
                enabled,
                capabilities,
            )
        };
        let disabled = HashSet::new();
        let capabilities = HashMap::from([(PROVIDER.to_owned(), Vec::new())]);
        for query in ["paste", " PASTE Open ", "paste:open", "paste :open"] {
            let action = opener(query).unwrap();
            assert!(current_provider(query, &action, None, None));
            assert_eq!(
                search(query, None, None),
                vec![(PROVIDER.to_owned(), action.clone())]
            );
            assert!(search(query, Some(&disabled), None).is_empty());
            assert!(search(query, None, Some(&capabilities)).is_empty());
            assert!(!current_provider(
                query,
                &action,
                Some(&HashSet::new()),
                None
            ));
            let mut forged = action;
            forged.args = Some("forged".to_owned());
            assert!(!current_provider(query, &forged, None, None));
        }
        for query in ["paste Beta", "paste:run:2", "pasteopen"] {
            assert!(opener(query).is_none());
            assert!(search(query, None, None).is_empty());
        }
    }

    #[::core::prelude::v1::test]
    fn hidden_paste_popup_rollback_requires_the_same_activation_and_presentation() {
        use super::gesture_paste_popup_attempt_current;
        assert!(gesture_paste_popup_attempt_current(4, 4, (false, true), (false, true)));
        assert!(!gesture_paste_popup_attempt_current(4, 5, (false, true), (false, true)));
        assert!(!gesture_paste_popup_attempt_current(4, 4, (false, true), (true, false)));
        assert!(!gesture_paste_popup_attempt_current(4, 4, (true, false), (false, true)));
    }

    #[::core::prelude::v1::test]
    fn gesture_paste_open_requires_exact_first_filtered_stock_row() {
        use super::{gesture_paste_open_row_current, LauncherResultOrigin, LauncherSearchResult, LauncherSearchResults, PROVIDER};
        use std::collections::{HashMap, HashSet};
        for query in ["paste", " PASTE Open ", "paste:open", "paste :open", "kind:paste paste"] {
            let row = LauncherSearchResult { action: multi_launcher::plugins::paste_sequence::open_action(),
                origin: LauncherResultOrigin::Provider(PROVIDER.into()), display_label: None, hide_description: false };
            let mut results = LauncherSearchResults::default();
            results.query = query.into();
            results.generation = 7;
            results.actions = vec![row.clone(), row.clone()];
            assert!(gesture_paste_open_row_current(&results, query, &row, 7, None, None));
            assert!(!gesture_paste_open_row_current(&results, query, &row, 6, None, None));
            assert!(!gesture_paste_open_row_current(&results, "paste daily", &row, 7, None, None));
            assert!(!gesture_paste_open_row_current(&results, query, &row, 7, Some(&HashSet::new()), None));
            let caps = HashMap::from([(PROVIDER.to_owned(), Vec::new())]);
            assert!(!gesture_paste_open_row_current(&results, query, &row, 7, None, Some(&caps)));
            let mut forged = row.clone();
            forged.display_label = Some("Other".into());
            assert!(!gesture_paste_open_row_current(&results, query, &forged, 7, None, None));
            forged = row.clone();
            forged.origin = LauncherResultOrigin::Saved;
            results.actions[0] = forged.clone();
            assert!(!gesture_paste_open_row_current(&results, query, &forged, 7, None, None));
            forged = row.clone();
            forged.action.action = "paste:run:2".into();
            results.actions[0] = forged.clone();
            assert!(!gesture_paste_open_row_current(&results, query, &forged, 7, None, None));
        }
    }

    #[test]
    fn paste_authoring_preserves_bound_rows_and_refuses_stale_canonical_saves() {
        use multi_launcher::paste_sequence::HotkeyChord;
        let directory = tempfile::tempdir().unwrap();
        let store = SequenceStore::new(directory.path().join(PASTE_SEQUENCES_FILE));
        let mut current = store.load().unwrap();
        let reference = Step::clipboard_history_reference("synthetic protected step");
        let mut original = SequenceDraft::new("Original", vec![reference.clone()]);
        original.hotkey = HotkeyChord::new("Ctrl+Shift+F12").ok();
        assert!(original.hotkey.is_some());
        let id = current.upsert(original).unwrap();
        store.commit(&mut current).unwrap();

        assert!(prepare_authoring_change(&current, AuthoringChange::Remove(id)).is_err());
        let mut draft = SequenceDraft::from_sequence(current.sequence(id).unwrap());
        let mut changed_binding = draft.clone();
        changed_binding.hotkey = None;
        assert!(
            prepare_authoring_change(&current, AuthoringChange::Save(changed_binding)).is_err()
        );
        draft.name = "Renamed".into();
        let (mut candidate, selected) =
            prepare_authoring_change(&current, AuthoringChange::Save(draft)).unwrap();
        assert_eq!(selected, Some(id));
        assert_eq!(candidate.sequence(id).unwrap().steps, vec![reference]);
        assert!(candidate.sequence(id).unwrap().hotkey.is_some());
        current
            .upsert(SequenceDraft::new(
                "Another",
                vec![Step::LiteralText {
                    text: "Safe".into(),
                }],
            ))
            .unwrap();
        store.commit(&mut current).unwrap();
        assert!(store.commit(&mut candidate).is_err());
        assert_eq!(store.load().unwrap().sequence(id).unwrap().name, "Original");
    }
}
