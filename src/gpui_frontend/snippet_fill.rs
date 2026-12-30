//! Retained fields for one checked Snippet Run.
use super::*;
mod jump;
use multi_launcher::plugins::snippets::SnippetInputKind;
use multi_launcher::snippet_prompt::{PromptError, PromptSession};

pub(super) const KEY: floating_workspace::FloatingWindowKey = floating_workspace::FloatingWindowKey::SnippetFill;
pub(super) const DEFAULT_SIZE: PreferredWindowSize = PreferredWindowSize { width: 620.0, height: 700.0 };
pub(super) const MIN_SIZE: PreferredWindowSize = PreferredWindowSize { width: 280.0, height: 180.0 };
// The stock maximum follows the viewport. Only the settings limit applies to
// the retained request, since fitting to a smaller client is temporary.
pub(super) const MAX_SIZE: PreferredWindowSize = PreferredWindowSize {
    width: multi_launcher::settings::utility_dialog_sizes::MAX_DIMENSION,
    height: multi_launcher::settings::utility_dialog_sizes::MAX_DIMENSION,
};

fn preview_title(alias: &str) -> String {
    format!("Preview Snippet — {alias}")
}

fn required_issue<'a>(key: &str, mut fields: impl Iterator<Item = (&'a str, &'a str)>) -> String {
    let label = fields.find(|(name, _)| *name == key).map_or(key, |(_, label)| label);
    format!("{label}: Enter a value for this required field.")
}

enum FieldInput {
    Single(Entity<InputState>),
    Multi(Entity<TextareaState>),
}

struct Field {
    key: String,
    label: String,
    required: bool,
    input: FieldInput,
    initial_value: String,
    initial_display: String,
}

fn restored_value(original: &str, initial_display: &str, current_display: &str) -> String {
    if current_display == initial_display { original.to_owned() } else { current_display.to_owned() }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StandaloneKey {
    Tab { backwards: bool },
    Escape,
}

impl StandaloneKey {
    fn from_keystroke(keystroke: &gpui::Keystroke) -> Option<Self> {
        let modifiers = keystroke.modifiers;
        if modifiers == Modifiers::default() && keystroke.key == "escape" {
            Some(Self::Escape)
        } else if keystroke.key == "tab" && !modifiers.control && !modifiers.alt && !modifiers.platform {
            Some(Self::Tab { backwards: modifiers.shift })
        } else {
            None
        }
    }
}

fn next_focus(current: Option<usize>, count: usize, backwards: bool) -> usize {
    match current {
        Some(index) if backwards => (index + count - 1) % count,
        Some(index) => (index + 1) % count,
        None if backwards => count - 1,
        None => 0,
    }
}

pub(super) fn issued_mount_is_current(
    issued: &utility_mount::MountReceipt,
    current: &utility_mount::MountReceipt,
    installed: bool,
    open: bool,
    pending: bool,
) -> bool {
    issued.is_current() && issued.matches(current) && installed && open && !pending
}

impl Field {
    fn value(&self, cx: &App) -> String {
        let displayed = match &self.input {
            FieldInput::Single(input) => input.read(cx).value().to_string(),
            FieldInput::Multi(input) => input.read(cx).value().to_string(),
        };
        restored_value(&self.initial_value, &self.initial_display, &displayed)
    }
}

pub(super) struct SnippetFill {
    jump: Option<jump::PreviewJump>,
    pub open: bool,
    pub(super) pending: bool,
    pub(super) session: Option<PromptSession>,
    pub(super) request: Option<external_launch::Request>,
    preview_parent: Option<(WeakEntity<snippets::SnippetsView>, snippets::PreviewLifecycleReceipt)>,
    pub(super) owner: utility_mount::MountOwner,
    pub(super) mount: utility_mount::MountReceipt,
    root: WeakEntity<RootWindow>,
    return_focus: Option<FocusHandle>,
    focus: FocusHandle,
    copy_focus: FocusHandle,
    cancel_focus: FocusHandle,
    resize_focus: FocusHandle,
    close_focus: FocusHandle,
    scroll: ScrollHandle,
    preview_scroll: ScrollHandle,
    alias: String,
    has_system_variables: bool,
    fields: Vec<Field>,
    subscriptions: Vec<Subscription>,
    preview: String,
    preview_issues: Vec<String>,
    feedback: Option<String>,
}

impl SnippetFill {
    pub(super) fn new(session: PromptSession, request: external_launch::Request, root: WeakEntity<RootWindow>, return_focus: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let mut subscriptions = Vec::new();
        let fields = session.fields().iter().map(|definition| {
            let value = session.value(&definition.name).unwrap_or_default().to_owned();
            let initial_value = value.clone();
            let input = match definition.input_kind {
                SnippetInputKind::SingleLine => {
                    let input = cx.new(|cx| InputState::new(window, cx));
                    input.update(cx, |input, cx| input.set_value(value, window, cx));
                    subscriptions.push(cx.subscribe(&input, |view: &mut Self, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) { view.field_changed(cx); }
                    }));
                    FieldInput::Single(input)
                }
                SnippetInputKind::Multiline => {
                    let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8));
                    input.update(cx, |input, cx| input.set_value(value, window, cx));
                    subscriptions.push(cx.subscribe(&input, |view: &mut Self, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) { view.field_changed(cx); }
                    }));
                    FieldInput::Multi(input)
                }
            };
            let initial_display = match &input {
                FieldInput::Single(input) => input.read(cx).value().to_string(),
                FieldInput::Multi(input) => input.read(cx).value().to_string(),
            };
            Field { key: definition.name.clone(), label: definition.display_label().into_owned(), required: definition.required,
                input, initial_value, initial_display }
        }).collect();
        let alias = session.alias().to_owned();
        let has_system_variables = session.has_system_variables();
        let host = window.window_handle().window_id();
        let prompt = cx.weak_entity();
        subscriptions.push(cx.intercept_keystrokes(move |event, window, cx| {
            let Some(key) = StandaloneKey::from_keystroke(&event.keystroke) else { return; };
            if window.window_handle().window_id() != host { return; }
            let handled = prompt.update(cx, |view, cx| {
                view.handle_standalone_key(key, window, cx)
            }).unwrap_or(false);
            if handled {
                window.prevent_default();
                cx.stop_propagation();
            }
        }));
        let mut view = Self { open: true, pending: false, session: Some(session), request: Some(request), preview_parent: None, owner, mount, root, return_focus,
            focus: cx.focus_handle(), copy_focus: cx.focus_handle(), cancel_focus: cx.focus_handle(), resize_focus: cx.focus_handle(), close_focus: cx.focus_handle(),
            jump: None, scroll: ScrollHandle::new(), preview_scroll: ScrollHandle::new(), alias, has_system_variables, fields,
            subscriptions, preview: String::new(), preview_issues: Vec::new(), feedback: None };
        view.refresh_preview(cx);
        view
    }

    pub(super) fn preview(session: PromptSession, parent: WeakEntity<snippets::SnippetsView>, preview_receipt: snippets::PreviewLifecycleReceipt,
        root: WeakEntity<RootWindow>, return_focus: Option<FocusHandle>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let owner = utility_mount::MountOwner::default();
        let mount = owner.attach();
        let mut subscriptions = Vec::new();
        let fields = session.fields().iter().map(|definition| {
            let value = session.value(&definition.name).unwrap_or_default().to_owned();
            let initial_value = value.clone();
            let input = match definition.input_kind {
                SnippetInputKind::SingleLine => {
                    let input = cx.new(|cx| InputState::new(window, cx));
                    input.update(cx, |input, cx| input.set_value(value, window, cx));
                    subscriptions.push(cx.subscribe(&input, |view: &mut Self, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) { view.field_changed(cx); }
                    }));
                    FieldInput::Single(input)
                }
                SnippetInputKind::Multiline => {
                    let input = cx.new(|cx| TextareaState::new(window, cx).auto_grow(3, 8));
                    input.update(cx, |input, cx| input.set_value(value, window, cx));
                    subscriptions.push(cx.subscribe(&input, |view: &mut Self, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) { view.field_changed(cx); }
                    }));
                    FieldInput::Multi(input)
                }
            };
            let initial_display = match &input { FieldInput::Single(input) => input.read(cx).value().to_string(), FieldInput::Multi(input) => input.read(cx).value().to_string() };
            Field { key: definition.name.clone(), label: definition.display_label().into_owned(), required: definition.required, input, initial_value, initial_display }
        }).collect();
        let alias = session.alias().to_owned();
        let has_system_variables = session.has_system_variables();
        let mut view = Self { open: true, pending: false, session: Some(session), request: None,
            preview_parent: Some((parent, preview_receipt)), owner, mount, root, return_focus,
            focus: cx.focus_handle(), copy_focus: cx.focus_handle(), cancel_focus: cx.focus_handle(), resize_focus: cx.focus_handle(), close_focus: cx.focus_handle(),
            jump: None, scroll: ScrollHandle::new(), preview_scroll: ScrollHandle::new(), alias, has_system_variables, fields,
            subscriptions, preview: String::new(), preview_issues: Vec::new(), feedback: None };
        view.refresh_preview(cx);
        view
    }

    fn reveal_field(&self, index: usize) {
        if index == 0 && self.preview_parent.is_some() {
            // Preserve the padding and required caption above the first input.
            self.scroll.set_offset(point(px(0.), px(0.)));
        } else {
            self.scroll.scroll_to_item(index);
        }
    }

    pub(super) fn focus_initial(&self, window: &mut Window, cx: &mut App) {
        let initial = self.session.as_ref().and_then(|session| session.initial_focus());
        if let Some((index, field)) = self.fields.iter().enumerate().find(|(_, field)| Some(field.key.as_str()) == initial) {
            self.reveal_field(index);
            match &field.input {
                FieldInput::Single(input) => input.focus_handle(cx).focus(window, cx),
                FieldInput::Multi(input) => input.focus_handle(cx).focus(window, cx),
            }
        } else { self.focus.focus(window, cx); }
    }

    pub(super) fn contains_focus(&self, window: &Window, cx: &App) -> bool {
        self.focus.contains_focused(window, cx)
            || self.focus.is_focused(window)
            || (self.preview_parent.is_none()
                && (self.resize_focus.is_focused(window) || self.close_focus.is_focused(window)))
    }

    pub(super) fn floating_mount(&self) -> Option<floating_workspace::MountIdentity> {
        (self.open && self.preview_parent.is_none() && self.mount.is_current()).then(|| {
            floating_workspace::MountIdentity {
                generation: self.mount.generation(),
                session_epoch: self.mount.owner_identity(),
            }
        })
    }

    pub(super) fn resize_focused(&self, window: &Window) -> bool {
        self.resize_focus.is_focused(window)
    }

    pub(super) fn focus_resize(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.resize_focus.focus(window, cx);
    }

    pub(super) fn focus_host(&self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.contains_focus(window, cx) {
            self.focus_initial(window, cx);
        }
    }

    fn handle_standalone_key(
        &mut self, key: StandaloneKey, window: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let Some(mount) = self.floating_mount() else { return false; };
        if !window.is_window_active() || window.has_active_dialog(cx)
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return false;
        }
        let field_count = self.fields.len();
        let focused = self.fields.iter().position(|field| match &field.input {
            FieldInput::Single(input) => input.focus_handle(cx).is_focused(window),
            FieldInput::Multi(input) => input.focus_handle(cx).is_focused(window),
        }).or_else(|| self.copy_focus.is_focused(window).then_some(field_count))
          .or_else(|| self.cancel_focus.is_focused(window).then_some(field_count + 1));
        if focused.is_none() && !self.focus.is_focused(window)
            && !(key == StandaloneKey::Escape && self.close_focus.is_focused(window))
        {
            return false;
        }
        let Some(root) = self.root.upgrade() else { return false; };
        let (escape_latched, effect_pending) = {
            let host = root.read(cx);
            if host.snippet_fill.as_ref().map(Entity::entity_id) != Some(cx.entity_id())
                || !host.floating_workspace.is_mounted(KEY, mount)
                || host.restart_admission.is_fenced()
                || host.action_sheet.is_some()
                || !host.native_window.is_some_and(|native| {
                    native_window_is_valid(native) && current_foreground_identity() == Some(native.identity)
                })
            {
                return false;
            }
            (host.pane_escape_latched,
                self.pending || host.floating_workspace.active_capture().is_some_and(|active| active.payload.window == KEY))
        };
        let StandaloneKey::Tab { backwards } = key else {
            if escape_latched {
                return true;
            }
            // The root clears this on release and on a fresh native Escape.
            // Record the press even when IME owns it, so a held repeat cannot
            // dismiss the form after the input has unmarked its composition.
            root.update(cx, |root, _| root.pane_escape_latched = true);
            if effect_pending {
                return true;
            }
            if focused.and_then(|index| self.fields.get(index)).is_some_and(|field| match &field.input {
                FieldInput::Single(input) => input.read(cx).has_active_composition(),
                FieldInput::Multi(input) => input.read(cx).has_active_composition(),
            }) {
                return false;
            }
            self.cancel(window, cx);
            return true;
        };
        if self.field_is_composing(cx) { return false; }
        if effect_pending {
            return true;
        }
        let current = focused.or_else(|| {
            let initial = self.session.as_ref()?.initial_focus()?;
            self.fields.iter().position(|field| field.key == initial)
        });
        let index = next_focus(current, field_count + 2, backwards);
        if index == field_count {
            self.copy_focus.focus(window, cx);
        } else if index == field_count + 1 {
            self.cancel_focus.focus(window, cx);
        } else {
            self.scroll.scroll_to_item(index);
            match &self.fields[index].input {
                FieldInput::Single(input) => input.focus_handle(cx).focus(window, cx),
                FieldInput::Multi(input) => input.focus_handle(cx).focus(window, cx),
            }
        }
        true
    }

    fn cycle_preview_focus(&self, backwards: bool, window: &mut Window, cx: &mut App) {
        let field_count = self.fields.len();
        let current = self.fields.iter().position(|field| match &field.input {
            FieldInput::Single(input) => input.focus_handle(cx).is_focused(window),
            FieldInput::Multi(input) => input.focus_handle(cx).is_focused(window),
        }).or_else(|| self.cancel_focus.is_focused(window).then_some(field_count));
        let index = next_focus(current, field_count + 1, backwards);
        if index == field_count {
            self.cancel_focus.focus(window, cx);
            return;
        }
        self.reveal_field(index);
        match &self.fields[index].input {
            FieldInput::Single(input) => input.focus_handle(cx).focus(window, cx),
            FieldInput::Multi(input) => input.focus_handle(cx).focus(window, cx),
        }
    }

    fn field_is_composing(&self, cx: &App) -> bool {
        self.fields.iter().any(|field| match &field.input {
            FieldInput::Single(input) => input.read(cx).has_active_composition(),
            FieldInput::Multi(input) => input.read(cx).has_active_composition(),
        })
    }

    fn field_changed(&mut self, cx: &mut Context<Self>) {
        self.feedback = None;
        self.refresh_preview(cx);
    }

    fn refresh_preview(&mut self, cx: &mut Context<Self>) {
        self.jump = None;
        let Some(session) = self.session.as_mut() else { return; };
        for field in &self.fields {
            let value = field.value(cx);
            session.set_value(&field.key, value);
        }
        match session.preview() {
            Ok(preview) => {
                self.preview = preview.text;
                self.preview_issues = preview.issues.into_iter().map(|issue| match issue.kind {
                    multi_launcher::snippet_prompt::PromptIssueKind::RequiredValueEmpty =>
                        required_issue(&issue.key, self.fields.iter().map(|field| (field.key.as_str(), field.label.as_str()))),
                    multi_launcher::snippet_prompt::PromptIssueKind::MissingValue => format!("{} is missing.", issue.key),
                    _ => "The snippet cannot be rendered.".to_owned(),
                }).collect();
            }
            Err(_) => { self.preview.clear(); self.preview_issues = vec!["The snippet cannot be rendered.".into()]; }
        }
        cx.notify();
    }

    pub(super) fn restart_draft(&self, cx: &App) -> Option<Vec<String>> {
        self.open.then(|| self.fields.iter().map(|field| field.value(cx)).collect())
    }

    pub(super) fn take_session(&mut self, cx: &mut Context<Self>) -> Option<PromptSession> {
        let mut session = self.session.take()?;
        for field in &self.fields {
            let value = field.value(cx);
            session.set_value(&field.key, value);
        }
        self.pending = true;
        self.feedback = None;
        for field in &self.fields {
            match &field.input {
                FieldInput::Single(input) => input.update(cx, |input, cx| input.set_readonly(true, cx)),
                FieldInput::Multi(input) => input.update(cx, |input, cx| input.set_readonly(true, cx)),
            }
        }
        cx.notify();
        Some(session)
    }

    pub(super) fn refuse_stale_source(&mut self, mount: &utility_mount::MountReceipt, cx: &mut Context<Self>) {
        if issued_mount_is_current(mount, &self.mount, true, self.open, self.pending) && self.session.is_some() {
            self.set_copy_feedback(PromptError::StaleSnippet);
            cx.notify();
        }
    }

    fn set_copy_feedback(&mut self, error: PromptError) {
        self.feedback = Some(match error {
            PromptError::RequiredValueEmpty | PromptError::MissingValue => "Complete the required fields.",
            PromptError::StaleSnippet => "The saved snippet changed. Close and reopen it.",
            PromptError::Superseded => "The copy request was superseded. Try again.",
            _ => "Could not copy the snippet. Try again.",
        }.into());
    }

    pub(super) fn restore(&mut self, session: PromptSession, error: PromptError, cx: &mut Context<Self>) {
        self.session = Some(session);
        self.pending = false;
        self.set_copy_feedback(error);
        for field in &self.fields {
            match &field.input {
                FieldInput::Single(input) => input.update(cx, |input, cx| input.set_readonly(false, cx)),
                FieldInput::Multi(input) => input.update(cx, |input, cx| input.set_readonly(false, cx)),
            }
        }
        self.refresh_preview(cx);
        cx.notify();
    }

    pub(super) fn retire(&mut self, cx: &mut Context<Self>) {
        self.open = false;
        self.pending = false;
        self.session = None;
        self.request = None;
        self.fields.clear();
        self.subscriptions.clear();
        self.preview.clear();
        self.preview_issues.clear();
        self.owner.retire();
        cx.notify();
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || !self.open { return; }
        let owns = self.contains_focus(window, cx);
        let return_focus = self.return_focus.take();
        let preview_parent = self.preview_parent.take();
        self.retire(cx);
        if let Some((parent, receipt)) = preview_parent {
            let child = cx.entity_id();
            let _ = parent.update(cx, |parent, cx| parent.return_from_preview(&receipt, child, return_focus, owns, window, cx));
            return;
        }
        let _ = self.root.update(cx, |root, cx| {
            if owns && window.is_window_active() && !window.has_active_dialog(cx)
                && root.native_window.is_some_and(|native| current_foreground_identity() == Some(native.identity)) {
                if let Some(focus) = return_focus { focus.focus(window, cx); }
            }
            cx.notify();
        });
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.preview_parent.is_some() || self.pending || !self.open || !self.mount.is_current() || !window.is_window_active()
            || window.has_active_dialog(cx)
            || !(self.focus.is_focused(window) || self.focus.contains_focused(window, cx)) { return; }
        let Some(root) = self.root.upgrade() else { return; };
        let root_state = root.read(cx);
        let Some(native) = root_state.native_window else { return; };
        let host = window.window_handle();
        let revision = root_state.root_visibility.request_revision.load(Ordering::Acquire);
        let focus = window.focused(cx);
        if root_state.root_window.is_none_or(|current| current.window_id() != host.window_id())
            || !json_utility::native_host_current(&root_state.root_visibility, revision, Some(native), false)
            || current_foreground_identity() != Some(native.identity) { return; }
        let receipt = self.mount.clone();
        let weak = cx.entity().downgrade();
        let root = self.root.clone();
        window.defer(cx, move |window, app| {
            let _ = root.update(app, |root, cx| root.submit_snippet_fill(weak, receipt, host, native, revision, focus, window, cx));
        });
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn remembered_prompt_centers_at_its_own_size_and_survives_client_clipping() {
        use super::{AppliedWindowSize, DEFAULT_SIZE, KEY, PreferredWindowSize, fit_prompt_frame};
        use super::floating_workspace::{FloatingWorkspace, MountIdentity};

        let mut workspace = FloatingWorkspace::default();
        let mount = MountIdentity { generation: 1, session_epoch: 2 };
        workspace.mount(KEY, mount);
        let saved = PreferredWindowSize { width: 820., height: 480. };
        workspace.seed_preferred_size(KEY, saved);
        let full = AppliedWindowSize { width: 1200., height: 800. };
        workspace.set_client_viewport(full);
        let frame = fit_prompt_frame(&mut workspace).unwrap();
        assert_eq!((frame.fitted.x, frame.fitted.y), (190., 160.));
        workspace.set_client_viewport(AppliedWindowSize { width: 250., height: 150. });
        let small = fit_prompt_frame(&mut workspace).unwrap();
        assert_eq!((small.fitted.x, small.fitted.y), (0., 0.));
        assert_eq!((small.fitted.width, small.fitted.height), (250., 150.));
        assert_eq!(small.requested, frame.requested);
        assert_eq!(workspace.preferred_size(KEY, DEFAULT_SIZE), saved);
        workspace.set_client_viewport(full);
        assert_eq!(fit_prompt_frame(&mut workspace), Some(frame));
    }

    #[test]
    fn single_line_projection_preserves_unchanged_default() {
        assert_eq!(super::restored_value("one\r\ntwo", "one two", "one two"), "one\r\ntwo");
        assert_eq!(super::restored_value("one\r\ntwo", "one two", "edited"), "edited");
    }

    #[test]
    fn standalone_escape_requires_unmodified_escape() {
        use super::{StandaloneKey, gpui::Keystroke};

        assert_eq!(StandaloneKey::from_keystroke(&Keystroke::parse("escape").unwrap()), Some(StandaloneKey::Escape));
        assert_eq!(StandaloneKey::from_keystroke(&Keystroke::parse("shift-escape").unwrap()), None);
        assert_eq!(StandaloneKey::from_keystroke(&Keystroke::parse("shift-tab").unwrap()), Some(StandaloneKey::Tab { backwards: true }));
    }

    #[test]
    fn standalone_tab_wraps_name_copy_cancel_in_both_directions() {
        let (name, copy, cancel, count) = (0, 1, 2, 3);
        assert_eq!(super::next_focus(Some(name), count, false), copy);
        assert_eq!(super::next_focus(Some(copy), count, false), cancel);
        assert_eq!(super::next_focus(Some(cancel), count, false), name);
        assert_eq!(super::next_focus(Some(name), count, true), cancel);
        assert_eq!(super::next_focus(Some(cancel), count, true), copy);
    }

    #[test]
    fn inline_preview_uses_draft_alias_and_display_label_for_required_feedback() {
        assert_eq!(super::preview_title("parity-preview"), "Preview Snippet — parity-preview");
        let fields = [("other", "Other"), ("name", "Name")];
        assert_eq!(super::required_issue("name", fields.into_iter()), "Name: Enter a value for this required field.");
        assert_eq!(super::required_issue("absent", fields.into_iter()), "absent: Enter a value for this required field.");
    }

    #[test]
    fn inline_preview_focus_cycles_fields_and_return_to_editor() {
        let (first, last, return_to_editor, count) = (0, 1, 2, 3);
        assert_eq!(super::next_focus(Some(last), count, false), return_to_editor);
        assert_eq!(super::next_focus(Some(return_to_editor), count, false), first);
        assert_eq!(super::next_focus(Some(first), count, true), return_to_editor);
        assert_eq!(super::next_focus(None, count, true), return_to_editor);
    }

    #[test]
    fn deferred_copy_rejects_replaced_or_uninstalled_mount() {
        let owner = super::utility_mount::MountOwner::default();
        let issued = owner.attach();
        assert!(super::issued_mount_is_current(&issued, &issued, true, true, false));
        assert!(!super::issued_mount_is_current(&issued, &issued, false, true, false));
        assert!(!super::issued_mount_is_current(&issued, &issued, true, true, true));
        let replacement = owner.attach();
        assert!(!super::issued_mount_is_current(&issued, &replacement, true, true, false));
        owner.retire();
        assert!(!super::issued_mount_is_current(&replacement, &replacement, true, true, false));
    }
}

pub(super) fn sync_floating_mount(root: &mut RootWindow, cx: &Context<RootWindow>) {
    let mount = root.snippet_fill.as_ref().and_then(|view| view.read(cx).floating_mount());
    if let Some(mount) = mount {
        if !root.floating_workspace.is_mounted(KEY, mount) {
            root.floating_workspace.retire(KEY);
            root.floating_workspace.mount(KEY, mount);
            root.seed_attached_utility_size(KEY, cx);
        }
    } else {
        root.floating_workspace.retire(KEY);
    }
}

fn fit_prompt_frame(
    workspace: &mut floating_workspace::FloatingWorkspace,
) -> Option<floating_workspace::FittedFloatingRect> {
    let preferred = workspace.preferred_size(KEY, DEFAULT_SIZE);
    workspace.fit_client_window(KEY, preferred, None)
}

pub(super) fn render_current_frame(
    root: &mut RootWindow,
    cx: &mut Context<RootWindow>,
    metrics: multi_launcher::gui::theme::ThemeMetrics,
    palette: multi_launcher::gui::theme::SemanticPalette,
) -> Option<AnyElement> {
    let view = root.snippet_fill.clone()?;
    let prompt = view.read(cx);
    let mount = prompt.floating_mount()?;
    let pending = prompt.pending;
    let resize_focus = prompt.resize_focus.clone();
    let fitted = fit_prompt_frame(&mut root.floating_workspace)?;
    let capture = root.floating_workspace.reserve_capture(KEY, mount, floating_workspace::PointerKind::Resize)?;
    let grip = FloatingWorkspacePointerPayload { capture, resize: None, geometry: fitted };
    let press = grip.clone();
    let grip_view = view.downgrade();
    // Standalone Tab is intercepted before the toolkit keymap. This tab group
    // still provides the authored control order in the platform focus tree.
    let content = div().id("snippet-fill-frame-content")
        .relative().flex().flex_col().flex_1().min_h_0().tab_group()
        .child(view)
        .child(div().id("snippet-fill-resize")
            .absolute().bottom_0().right_0().size(px(18.0))
            .cursor(CursorStyle::ResizeUpLeftDownRight)
            .role(Role::Button).aria_label("Resize Fill Snippet")
            .track_focus(&resize_focus).tab_index(0).tab_stop(false)
            .text_color(appearance::to_hsla(palette.control_border))
            .child("↘")
            .on_mouse_down(MouseButton::Left, cx.listener(move |root, event: &MouseDownEvent, window, cx| {
                if !pending {
                    root.begin_floating_workspace_pointer_capture(&press, event.position, window, cx);
                    cx.stop_propagation();
                }
            }))
            .on_drag(grip, |_, _, _, cx| cx.new(|_| Empty))
            .on_key_down(cx.listener(move |root, event: &KeyDownEvent, window, cx| {
                if pending || !root.floating_workspace_mount_is_current(KEY, mount, cx)
                    || !root.snippet_fill.as_ref().is_some_and(|view| view.read(cx).resize_focused(window))
                    || !window.is_window_active() || window.has_active_dialog(cx) {
                    return;
                }
                let modifiers = event.keystroke.modifiers;
                let key = event.keystroke.key.as_str();
                if modifiers != Modifiers::default() {
                    return;
                } else if key == "escape" {
                    window.prevent_default();
                    cx.stop_propagation();
                    if !event.is_held {
                        root.pane_escape_latched = true;
                        let grip_view = grip_view.clone();
                        window.defer(cx, move |window, app| {
                            let _ = grip_view.update(app, |view, cx| {
                                if view.floating_mount() == Some(mount) && view.resize_focused(window)
                                    && window.is_window_active() && !window.has_active_dialog(cx)
                                {
                                    view.cancel(window, cx);
                                }
                            });
                        });
                    }
                } else if !root.floating_workspace.active_capture().is_some_and(|active| active.payload.window == KEY)
                    && root.resize_floating_workspace_by_key(KEY, mount, key, window, cx)
                {
                    window.prevent_default();
                    cx.stop_propagation();
                }
            })));
    Some(floating_workspace::floating_frame(
        "snippet-fill-frame".into(), "Fill Snippet", fitted.relative_to(root.root_scroll.bounds().origin),
        appearance::to_hsla(palette.window_surface), appearance::to_hsla(palette.control_border),
        metrics.corner_radius, Empty, content,
    )
    .capture_any_mouse_down(cx.listener(move |root, _, _, cx| {
        if root.floating_workspace_mount_is_current(KEY, mount, cx) {
            root.capture_root_pointer_down(cx);
            if root.floating_workspace.raise(KEY) {
                cx.notify();
            }
        }
    }))
    .on_drag_move(cx.listener(|root, event: &DragMoveEvent<FloatingWorkspacePointerPayload>, _, cx| {
        let payload = event.drag(cx).clone();
        root.update_floating_workspace_pointer_drag(KEY, &payload, event.event.position, cx);
    }))
    .into_any_element())
}

impl Render for SnippetFill {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let publisher = self.prepare_preview_jump(window, cx);
        let mount = self.mount.clone();
        let key_mount = mount.clone();
        let standalone = self.preview_parent.is_none();
        let palette = appearance::current(cx).palette;
        let close_mount = mount.clone();
        let mut panel = div().id("snippet-fill").track_focus(&self.focus).w_full().flex().flex_col()
            .flex_1().min_h_0()
            .key_context(if standalone { "SnippetFillWindow" } else { "SnippetPreviewPrompt" })
            .capture_key_down(cx.listener(move |view, event: &KeyDownEvent, window, cx| {
                if !key_mount.is_current() || !key_mount.matches(&view.mount) || !view.open
                    || !window.is_window_active() || window.has_active_dialog(cx)
                    || !(view.focus.is_focused(window) || view.focus.contains_focused(window, cx))
                    || view.field_is_composing(cx) { return; }
                let key = event.keystroke.key.as_str();
                let modifiers = event.keystroke.modifiers;
                if !standalone && key == "escape" && modifiers == Modifiers::default() {
                    window.prevent_default(); cx.stop_propagation();
                    if !event.is_held {
                        view.cancel(window, cx);
                    }
                } else if !standalone && key == "tab" && !modifiers.control && !modifiers.alt && !modifiers.platform {
                    window.prevent_default(); cx.stop_propagation();
                    view.cycle_preview_focus(modifiers.shift, window, cx);
                } else if key == "enter" && modifiers.control && !modifiers.alt && !modifiers.platform && !modifiers.shift {
                    window.prevent_default(); cx.stop_propagation();
                    if !event.is_held { view.submit(window, cx); }
                }
            }))
            .when(standalone, |panel| panel.child(
                div().id("snippet-fill-title").flex().items_center().flex_shrink_0().h(px(43.0)).px(px(4.0))
                    .bg(appearance::to_hsla(palette.control_active_fill))
                    .child(div().flex_1().min_w_0().pl(px(28.0)).flex().justify_center()
                        .child(Label::new(format!("Fill Snippet — {}", self.alias)).id("snippet-fill-alias-title")
                            .text_size(px(17.0)).truncate()))
                    .child(Button::new("snippet-fill-title-close").small().ghost().w(px(28.0)).h(px(28.0)).px_0()
                        .accessibility_label("Close Fill Snippet").track_focus(&self.close_focus).tab_stop(false).disabled(self.pending)
                        .child(Label::new("×").id("snippet-fill-title-close-glyph").text_size(px(20.0)))
                        .on_click(cx.listener(move |view, _, window, cx| {
                            if close_mount.is_current() && close_mount.matches(&view.mount)
                                && window.is_window_active() && !window.has_active_dialog(cx)
                            { view.cancel(window, cx); }
                        })))))
            .when(!standalone, |panel| panel
                .child(Label::new(preview_title(&self.alias)).id("snippet-preview-title")
                    .text_size(px(17.)).px_2().pt_2().truncate())
                .child(Label::new("Preview mode: Copying is disabled.").id("snippet-preview-warning")
                    .text_sm().px_2().text_color(appearance::to_hsla(palette.warning))));
        let mut fields_panel = div().id("snippet-fill-fields").flex().flex_col().gap_2()
            .flex_1().min_h_0().px(px(8.0)).pt(px(9.0)).pb(px(8.0))
            .overflow_y_scroll().track_scroll(&self.scroll);
        let warning = appearance::to_hsla(palette.warning);
        let error = appearance::to_hsla(palette.error);
        for (index, field) in self.fields.iter().enumerate() {
            let label = if field.required { format!("{} *", field.label) } else { field.label.clone() };
            let row = div().id(SharedString::from(format!("snippet-fill-field-{}", field.key)))
                .flex().flex_col().flex_shrink_0().gap(px(10.0))
                .child(div().flex().items_center().gap(px(5.0))
                    .child(Label::new(field.label.clone()).id("snippet-fill-field-caption").text_sm())
                    .when(field.required, |labels| labels
                        .child(div().size(px(7.0)).flex_shrink_0().rounded_full().bg(warning))
                        .child(Label::new("Required").id("snippet-fill-required").text_sm().text_color(warning))));
            let input = match &field.input {
                FieldInput::Single(input) => Input::new(input).small().h(px(24.0))
                    .bg(appearance::to_hsla(palette.window_surface)).aria_label(label).tab_index(0).into_any_element(),
                FieldInput::Multi(input) => Textarea::new(input).aria_label(label).tab_index(0).into_any_element(),
            };
            fields_panel = fields_panel.child(row.child(self.preview_target(input, Some(index), cx)));
        }
        {
            let rule = appearance::to_hsla(palette.control_border);
            let preview = div().id("snippet-fill-preview").min_h(px(64.0)).max_h(px(150.0))
                .overflow_y_scroll().track_scroll(&self.preview_scroll).px(px(4.0)).py(px(2.0))
                .border_1().border_color(rule).rounded(px(3.0))
                .child(Label::new(self.preview.clone()).id("snippet-fill-preview-value").text_sm());
            fields_panel = fields_panel
                .child(div().flex_shrink_0().mt(px(3.0)).h(px(1.0)).bg(rule))
                .child(Label::new("Preview").id("snippet-fill-preview-heading").text_size(px(17.0)).line_height(px(19.0)))
                .children(self.preview_issues.iter().enumerate().map(|(index, issue)| {
                    div().flex().items_center().gap(px(5.0)).min_h(px(20.0))
                        .child(div().size(px(7.0)).flex_shrink_0().rounded_full().bg(error))
                        .child(Label::new(issue.clone()).id(("snippet-fill-preview-issue", index))
                            .text_sm().text_color(error))
                }))
                .child(preview.vertical_scrollbar(&self.preview_scroll));
            if self.has_system_variables {
                panel = panel.child(Label::new("Automatic values are captured once per run; unavailable clipboard or window-title values are empty.")
                    .id("snippet-fill-system-hint").text_sm().px(px(8.0)).pt(px(8.0)));
            }
            panel = panel.child(fields_panel.vertical_scrollbar(&self.scroll));
        }
        if let Some(feedback) = &self.feedback {
            panel = panel.child(Label::new(feedback.clone()).id("snippet-fill-feedback")
                .when(standalone, |label| label.text_sm().px(px(8.0)).text_color(appearance::to_hsla(palette.error))));
        }
        let submit_mount = mount.clone();
        panel.child(div().flex()
            .flex_shrink_0().gap(px(6.0)).px(px(8.0)).py(px(8.0))
            .when(self.preview_parent.is_none(), |row| row.child(Button::new("snippet-fill-copy").small().h(px(28.0)).label("Copy").track_focus(&self.copy_focus).tab_index(0).tab_stop(true).disabled(self.pending)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if submit_mount.is_current() && submit_mount.matches(&view.mount) { view.submit(window, cx); }
                }))))
            .child(self.preview_target(Button::new("snippet-fill-cancel").when(standalone, |button| button.small().h(px(28.0)).tab_index(0).tab_stop(true)).label(if self.preview_parent.is_some() { "Return to Editor" } else { "Cancel" }).track_focus(&self.cancel_focus).disabled(self.pending)
                .on_click(cx.listener(move |view, _, window, cx| {
                    if mount.is_current() && mount.matches(&view.mount) { view.cancel(window, cx); }
                })).into_any_element(), None, cx)))
            .children(publisher)
    }
}
