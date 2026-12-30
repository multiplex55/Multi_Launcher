//! Saved shell command editor. Execution remains owned by the shell plugin.
use super::*;
use multi_launcher::plugins::shell::{self, ShellCmdBaseline, ShellCmdEntry, ShellCmdSnapshot};
use multi_launcher::settings::PluginMembershipTarget;
use std::sync::atomic::{AtomicBool, AtomicUsize};

fn membership_enabled(enabled: Option<&HashSet<String>>, pending: Option<PluginMembershipTarget>) -> bool {
    pending != Some(PluginMembershipTarget::Shell)
        && enabled.is_none_or(|set| set.contains(PluginMembershipTarget::Shell.id()))
}

impl RootWindow {
    pub(super) fn shell_direct_current(&self, query: &str, action: &Action) -> bool {
        membership_enabled(self.enabled_plugins.as_ref(), self.plugin_membership_pending)
            && current_provider(query, action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }
}

// The modal and its background work can outlive each other. Keep both in
// membership admission until the actual owner and all workers have drained.
#[derive(Clone, Default)]
pub(super) struct Host {
    epoch: Arc<AtomicU64>,
    modal: Arc<AtomicBool>,
    workers: Arc<AtomicUsize>,
}

impl Host {
    pub(super) fn blocks_membership_change(&self) -> bool {
        self.modal.load(Ordering::Acquire) || self.workers.load(Ordering::Acquire) != 0
    }

    pub(super) fn retire(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
    }

    fn begin(&self) -> Option<ModalLease> {
        if self.workers.load(Ordering::Acquire) != 0
            || self.modal.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).is_err()
        {
            return None;
        }
        let epoch = self.epoch.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        Some(ModalLease { host: self.clone(), epoch })
    }

    fn worker(&self) -> WorkerLease {
        self.workers.fetch_add(1, Ordering::AcqRel);
        WorkerLease(self.clone())
    }

    fn current(&self, epoch: u64) -> bool {
        self.modal.load(Ordering::Acquire) && self.epoch.load(Ordering::Acquire) == epoch
    }
}

struct ModalLease { host: Host, epoch: u64 }
impl Drop for ModalLease {
    fn drop(&mut self) {
        self.host.retire();
        self.host.modal.store(false, Ordering::Release);
    }
}

struct WorkerLease(Host);
impl Drop for WorkerLease {
    fn drop(&mut self) {
        self.0.workers.fetch_sub(1, Ordering::AcqRel);
    }
}

pub(super) fn current_provider(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    search_providers::shell_rows(query, enabled, caps).contains(action)
}

// Text inputs may normalize line endings. Keep the stored text when the
// displayed value has not changed.
fn preserve_original(original: Option<&str>, initial: Option<&str>, displayed: String) -> String {
    if initial == Some(displayed.as_str()) {
        if let Some(original) = original {
            return original.to_owned();
        }
    }
    displayed
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CommandField {
    Name,
    Command,
}

fn draft_issue(
    name: &str,
    command: &str,
    composing_name: bool,
    composing_command: bool,
) -> Option<(CommandField, &'static str)> {
    // Keep focus in the composing control before checking the committed text.
    if composing_name {
        Some((CommandField::Name, "Finish entering the name before saving."))
    } else if composing_command {
        Some((CommandField::Command, "Finish entering the command before saving."))
    } else if name.trim().is_empty() {
        Some((CommandField::Name, "Enter a command name."))
    } else if command.trim().is_empty() {
        Some((CommandField::Command, "Enter command text."))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::{Host, OperationLease, PluginMembershipTarget, local_interaction_current, membership_enabled, preserve_original};
    use std::collections::HashSet;

    #[test]
    fn shell_editor_validation_targets_first_missing_field_without_trimming_multiline_text() {
        use super::{CommandField, draft_issue};
        for (name, command, expected) in [
            ("", "", CommandField::Name),
            (" \t", "fixture", CommandField::Name),
            ("fixture", "\r\n  ", CommandField::Command),
        ] {
            let (field, message) = draft_issue(name, command, false, false).unwrap();
            assert_eq!(field, expected);
            assert!(!message.is_empty());
        }
        assert_eq!(draft_issue(" fixture ", "  first\r\nsecond\n", false, false), None);
    }

    #[test]
    fn shell_editor_save_waits_for_composition_even_with_a_valid_previous_value() {
        use super::{CommandField, draft_issue};
        assert_eq!(draft_issue("name", "previous", true, false).unwrap().0, CommandField::Name);
        assert_eq!(draft_issue("name", "previous", false, true).unwrap().0, CommandField::Command);
        assert_eq!(draft_issue("", "", false, true).unwrap().0, CommandField::Command);
    }

    #[::core::prelude::v1::test]
    fn membership_fences_only_shell_and_preserves_siblings() {
        let enabled = HashSet::from(["shell", "system", "custom"].map(str::to_owned));
        assert!(membership_enabled(Some(&enabled), None));
        assert!(!membership_enabled(Some(&enabled), Some(PluginMembershipTarget::Shell)));
        assert!(membership_enabled(Some(&enabled), Some(PluginMembershipTarget::System)));
        assert!(!membership_enabled(None, Some(PluginMembershipTarget::Shell)));
        assert!(!membership_enabled(Some(&HashSet::new()), None));
        assert!(membership_enabled(None, None));
    }

    #[::core::prelude::v1::test]
    fn modal_and_worker_drain_block_membership_and_revoke_old_authority() {
        let host = Host::default();
        assert!(!host.blocks_membership_change());
        let modal = host.begin().unwrap();
        let epoch = modal.epoch;
        assert!(host.current(epoch));
        assert!(host.blocks_membership_change());
        assert!(host.begin().is_none());
        let worker = host.worker();
        drop(modal);
        assert!(!host.current(epoch));
        assert!(host.blocks_membership_change());
        assert!(host.begin().is_none());
        drop(worker);
        assert!(!host.blocks_membership_change());
        host.retire();
        let next = host.begin().unwrap();
        assert!(host.current(next.epoch));
        assert!(!host.current(epoch));
        host.retire();
        assert!(!host.current(next.epoch));
        drop(next);
        assert!(!host.blocks_membership_change());
    }

    #[test]
    fn local_dismissal_requires_current_owned_nonpending_modal() {
        assert!(local_interaction_current(4, 4, false, true, true));
        assert!(!local_interaction_current(3, 4, false, true, true));
        assert!(!local_interaction_current(4, 4, true, true, true));
        assert!(!local_interaction_current(4, 4, false, false, true));
        assert!(!local_interaction_current(4, 4, false, true, false));
        // A visibility revision can invalidate effect authority while the
        // currently owned dialog remains locally dismissible.
        let origin_current = false;
        let local = local_interaction_current(4, 4, false, true, true);
        assert!(local);
        assert!(!(local && origin_current));
    }

    #[test]
    fn operation_lease_revokes_old_and_replaced_tickets() {
        let lease = OperationLease::default();
        let worker = lease.clone();
        let first = lease.issue();
        assert!(worker.current(first));
        lease.revoke();
        assert!(!worker.current(first));
        let second = lease.issue();
        assert!(!worker.current(first));
        assert!(worker.current(second));
        let third = lease.issue();
        assert!(!worker.current(second));
        assert!(worker.current(third));
    }

    #[::core::prelude::v1::test]
    fn shell_editor_keeps_focus_when_form_unmounts_without_stealing_it_back() {
        use super::*;

        struct Form {
            editor: FocusHandle,
            field: FocusHandle,
            outside: FocusHandle,
            editing: bool,
        }

        impl Render for Form {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .size_full()
                    .child(
                        div().size(px(80.)).track_focus(&self.editor)
                            .children(self.editing.then(|| div().size(px(40.)).track_focus(&self.field))),
                    )
                    .child(div().size(px(40.)).track_focus(&self.outside))
            }
        }

        let app = gpui_test::TestAppContext::single();
        app.update(gpui_kit::init);
        let (handle, form) = app.update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                cx.new(|cx| Form {
                    editor: cx.focus_handle(),
                    field: cx.focus_handle(),
                    outside: cx.focus_handle(),
                    editing: true,
                })
            }).unwrap()
        });
        let mut visual = gpui_test::VisualTestContext::from_window(handle, &app);
        visual.update(|window, cx| {
            window.draw(cx).clear(cx);
            let field = form.read(cx).field.clone();
            let editor = form.read(cx).editor.clone();
            let outside = form.read(cx).outside.clone();
            field.focus(window, cx);
            window.draw(cx).clear(cx);
            assert!(editor.contains_focused(window, cx));
            retain_editor_focus(&editor, window, cx);
            form.update(cx, |form, cx| {
                form.editing = false;
                cx.notify();
            });
            window.draw(cx).clear(cx);
            assert!(editor.is_focused(window));
            outside.focus(window, cx);
            retain_editor_focus(&editor, window, cx);
            assert!(outside.is_focused(window));
        });
    }

    #[test]
    fn unchanged_display_preserves_original_line_endings() {
        assert_eq!(
            preserve_original(Some("one\r\ntwo"), Some("one\ntwo"), "one\ntwo".into()),
            "one\r\ntwo"
        );
        assert_eq!(
            preserve_original(Some("one\r\ntwo"), Some("one\ntwo"), "edited".into()),
            "edited"
        );
        assert_eq!(preserve_original(None, None, "new".into()), "new");
    }
}

#[derive(Clone)]
struct Origin {
    native: NativeWindow,
    visibility: RootVisibility,
    admission: Arc<RestartAdmission>,
    revision: u64,
    host: Host,
    epoch: u64,
}

impl Origin {
    fn current(&self) -> bool {
        self.host.current(self.epoch) && !self.admission.is_fenced()
            && current_foreground_identity() == Some(self.native.identity)
            && json_utility::native_host_current(
                &self.visibility,
                self.revision,
                Some(self.native),
                false,
            )
    }
}

enum Operation {
    Load,
    Apply(Option<ShellCmdBaseline>, Option<ShellCmdEntry>),
}

#[derive(Clone, Default)]
struct OperationLease(Arc<AtomicU64>);

impl OperationLease {
    fn issue(&self) -> u64 {
        self.0.fetch_add(1, Ordering::AcqRel).wrapping_add(1)
    }

    fn revoke(&self) {
        self.0.fetch_add(1, Ordering::AcqRel);
    }

    fn current(&self, ticket: u64) -> bool {
        self.0.load(Ordering::Acquire) == ticket
    }
}

struct Editor {
    _modal: ModalLease,
    focus: FocusHandle,
    name: Entity<InputState>,
    args: Entity<TextareaState>,
    snapshot: ShellCmdSnapshot,
    editing: bool,
    baseline: Option<ShellCmdBaseline>,
    initial_display: Option<(String, String)>,
    removing: Option<ShellCmdBaseline>,
    autocomplete: bool,
    keep_open: bool,
    loaded: bool,
    pending: bool,
    error: Option<String>,
    origin: Origin,
    revision: u64,
    lease: OperationLease,
    activation: Option<Subscription>,
    focus_guard: Option<Subscription>,
}

impl Drop for Editor {
    fn drop(&mut self) {
        self.lease.revoke();
    }
}

pub(super) fn open(
    native: NativeWindow,
    visibility: RootVisibility,
    admission: Arc<RestartAdmission>,
    host: Host,
    focus: FocusHandle,
    window: &mut Window,
    cx: &mut Context<RootWindow>,
) {
    if window.has_active_dialog(cx) || !window.is_window_active() { return; }
    let Some(modal) = host.begin() else { return; };
    let revision = visibility.request_revision.load(Ordering::Acquire);
    let origin = Origin {
        native,
        visibility,
        admission,
        revision,
        host,
        epoch: modal.epoch,
    };
    if !origin.current() {
        return;
    }
    let name = cx.new(|cx| InputState::new(window, cx));
    let args = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 12));
    let view = cx.new(|cx| Editor {
        _modal: modal,
        focus: cx.focus_handle(),
        name,
        args,
        snapshot: ShellCmdSnapshot::default(),
        editing: false,
        baseline: None,
        initial_display: None,
        removing: None,
        autocomplete: true,
        keep_open: false,
        loaded: false,
        pending: false,
        error: None,
        origin,
        revision: 0,
        lease: OperationLease::default(),
        activation: None,
        focus_guard: None,
    });
    view.update(cx, |view, cx| {
        view.focus_guard = Some(cx.on_focus_out(&view.focus, window, |view, _, _, cx| {
            view.lease.revoke();
            view.advance();
            cx.notify();
        }));
        view.activation = Some(cx.observe_window_activation(window, |view, window, cx| {
            if !window.is_window_active() {
                view.lease.revoke();
                view.advance();
                cx.notify();
            }
        }));
    });
    view.update(cx, |view, cx| view.run(Operation::Load, window, cx));
    let editor_focus = view.read(cx).focus.clone();
    focus.focus(window, cx);
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title("Shell Commands")
            .overlay_closable(false)
            .keyboard(false)
            .close_button(false)
            .child(view.clone())
    });
    editor_focus.focus(window, cx);
}

fn local_interaction_current(
    expected: u64,
    actual: u64,
    pending: bool,
    active: bool,
    owned: bool,
) -> bool {
    expected == actual && !pending && active && owned
}

// A focused child can disappear when the form is disabled or replaced.
// Keep ownership on the stable modal before that render, while focus is ours.
fn retain_editor_focus(editor: &FocusHandle, window: &mut Window, cx: &mut App) {
    if editor.contains_focused(window, cx) {
        editor.focus(window, cx);
    }
}

impl Editor {
    fn local_current(&self, revision: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let owned = window.has_active_dialog(cx)
            && (self.focus.is_focused(window) || self.focus.contains_focused(window, cx));
        local_interaction_current(
            revision,
            self.revision,
            self.pending,
            window.is_window_active(),
            owned,
        )
    }

    fn active(&self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.local_current(self.revision, window, cx) && self.origin.current()
    }

    fn advance(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn current(&self, revision: u64, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.revision == revision && self.active(window, cx)
    }

    fn start(
        &mut self,
        baseline: Option<ShellCmdBaseline>,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current(revision, window, cx) || self.editing || self.removing.is_some() {
            return;
        }
        retain_editor_focus(&self.focus, window, cx);
        self.advance();
        let entry = baseline.as_ref().map(ShellCmdBaseline::entry);
        let name = entry.map_or_else(String::new, |entry| entry.name.clone());
        let args = entry.map_or_else(String::new, |entry| entry.args.clone());
        self.autocomplete = entry.is_none_or(|entry| entry.autocomplete);
        self.keep_open = entry.is_some_and(|entry| entry.keep_open);
        self.baseline = baseline;
        self.removing = None;
        self.editing = true;
        self.error = None;
        self.name
            .update(cx, |input, cx| input.set_value(name, window, cx));
        self.args
            .update(cx, |input, cx| input.set_value(args, window, cx));
        self.initial_display = Some((
            self.name.read(cx).value().to_string(),
            self.args.read(cx).value().to_string(),
        ));
        cx.notify();
    }

    fn cancel(&mut self, revision: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.local_current(revision, window, cx) {
            return;
        }
        retain_editor_focus(&self.focus, window, cx);
        self.advance();
        self.editing = false;
        self.baseline = None;
        self.initial_display = None;
        self.removing = None;
        self.error = None;
        cx.notify();
    }

    fn save(&mut self, revision: u64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current(revision, window, cx) || !self.editing {
            return;
        }
        let name = self.name.read(cx).value().to_string();
        let args = self.args.read(cx).value().to_string();
        let original = self.baseline.as_ref().map(ShellCmdBaseline::entry);
        let entry = ShellCmdEntry {
            name: preserve_original(
                original.map(|entry| entry.name.as_str()),
                self.initial_display
                    .as_ref()
                    .map(|display| display.0.as_str()),
                name,
            ),
            args: preserve_original(
                original.map(|entry| entry.args.as_str()),
                self.initial_display
                    .as_ref()
                    .map(|display| display.1.as_str()),
                args,
            ),
            autocomplete: self.autocomplete,
            keep_open: self.keep_open,
        };
        if let Some((field, message)) = draft_issue(
            &entry.name,
            &entry.args,
            self.name.read(cx).has_active_composition(),
            self.args.read(cx).has_active_composition(),
        ) {
            self.error = Some(message.into());
            let focus = match field {
                CommandField::Name => self.name.focus_handle(cx),
                CommandField::Command => self.args.focus_handle(cx),
            };
            focus.focus(window, cx);
            cx.notify();
            return;
        }
        self.run(
            Operation::Apply(self.baseline.clone(), Some(entry)),
            window,
            cx,
        );
    }

    fn review_remove(
        &mut self,
        baseline: ShellCmdBaseline,
        revision: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.current(revision, window, cx) || self.editing || self.removing.is_some() {
            return;
        }
        retain_editor_focus(&self.focus, window, cx);
        self.advance();
        self.removing = Some(baseline);
        self.error = None;
        cx.notify();
    }

    fn run(&mut self, operation: Operation, window: &mut Window, cx: &mut Context<Self>) {
        // The initial load starts before the dialog is mounted.
        if self.pending {
            return;
        }
        let mutating = matches!(&operation, Operation::Apply(..));
        if mutating && !self.active(window, cx) {
            return;
        }
        let permit = if mutating {
            let Some(permit) = self.origin.admission.admit() else {
                return;
            };
            Some(permit)
        } else {
            None
        };
        // The initial load has no mounted editor. Refresh and Apply can
        // disable the focused control before the worker replies.
        retain_editor_focus(&self.focus, window, cx);
        self.advance();
        let lease = self.lease.clone();
        let ticket = lease.issue();
        self.pending = true;
        self.error = None;
        let origin = self.origin.clone();
        let work = origin.host.worker();
        let host = window.window_handle();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            let _work = work;
            match operation {
                Operation::Load => {
                    anyhow::ensure!(lease.current(ticket) && origin.current(), "The shell command editor is no longer active.");
                    shell::load_shell_cmd_snapshot(shell::SHELL_CMDS_FILE)
                }
                Operation::Apply(baseline, replacement) => shell::apply_shell_cmd_edit_checked(
                    shell::SHELL_CMDS_FILE,
                    baseline.as_ref(),
                    replacement,
                    || lease.current(ticket) && origin.current(),
                ),
            }
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = host.update(cx, |_, _, app| {
                let _ = weak.update(app, |view, cx| {
                    view.pending = false;
                    view.advance();
                    match result {
                        Ok(snapshot) => {
                            view.snapshot = snapshot;
                            view.loaded = true;
                            if mutating {
                                view.editing = false;
                                view.baseline = None;
                                view.initial_display = None;
                                view.removing = None;
                            }
                        }
                        Err(error) => {
                            if !mutating {
                                view.loaded = false;
                            }
                            view.error = Some(format!("{error:#}"));
                        }
                    }
                    cx.notify();
                });
            });
        })
        .detach();
        cx.notify();
    }
}

impl Render for Editor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let revision = self.revision;
        let mut body = div()
            .track_focus(&self.focus)
            .flex()
            .flex_col()
            .gap_2()
            .min_w(px(0.0));
        if self.editing {
            let autocomplete = self.autocomplete;
            let keep_open = self.keep_open;
            let autocomplete_owner = cx.entity().downgrade();
            let keep_open_owner = cx.entity().downgrade();
            body = body
                .child(Label::new(if self.baseline.is_some() {
                    "Edit command"
                } else {
                    "New command"
                }))
                .child(Label::new("Name"))
                .child(
                    Input::new(&self.name)
                        .aria_label("Command name")
                        .disabled(self.pending),
                )
                .child(Label::new("Command"))
                .child(Label::new("Enter inserts a new line in the command text.").text_sm())
                .child(
                    Textarea::new(&self.args)
                        .aria_label("Command text")
                        .disabled(self.pending),
                )
                .child(
                    Checkbox::new("shell-autocomplete")
                        .checked(autocomplete)
                        .disabled(self.pending)
                        .accessibility_label("Suggest in autocomplete")
                        .on_change(move |state, _, window, app| {
                            let _ = autocomplete_owner.update(app, |view, cx| {
                                if view.current(revision, window, cx) && view.editing {
                                    view.autocomplete = state == CheckboxState::Checked;
                                    cx.notify();
                                }
                            });
                        })
                        .child(settings_editor::checkbox_content(
                            "Suggest in autocomplete", autocomplete, cx,
                        )),
                )
                .child(
                    Checkbox::new("shell-keep-open")
                        .checked(keep_open)
                        .disabled(self.pending)
                        .accessibility_label("Keep command prompt open after run")
                        .on_change(move |state, _, window, app| {
                            let _ = keep_open_owner.update(app, |view, cx| {
                                if view.current(revision, window, cx) && view.editing {
                                    view.keep_open = state == CheckboxState::Checked;
                                    cx.notify();
                                }
                            });
                        })
                        .child(settings_editor::checkbox_content(
                            "Keep command prompt open after run", keep_open, cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("shell-save")
                                .label("Save")
                                .primary()
                                .disabled(self.pending)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.save(revision, window, cx)
                                })),
                        )
                        .child(
                            Button::new("shell-cancel-edit")
                                .label("Cancel")
                                .disabled(self.pending)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.cancel(revision, window, cx)
                                })),
                        ),
                );
        } else if let Some(reviewed) = self.removing.clone() {
            let confirmed = reviewed.clone();
            body = body
                .child(Label::new(format!(
                    "Remove command '{}'?",
                    reviewed.entry().name
                )))
                .child(
                    div()
                        .flex()
                        .gap_2()
                        .child(
                            Button::new("shell-confirm-remove")
                                .label("Remove")
                                .danger()
                                .disabled(self.pending)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    if view.current(revision, window, cx) && view.removing.is_some()
                                    {
                                        view.run(
                                            Operation::Apply(Some(confirmed.clone()), None),
                                            window,
                                            cx,
                                        );
                                    }
                                })),
                        )
                        .child(
                            Button::new("shell-cancel-remove")
                                .label("Cancel")
                                .disabled(self.pending)
                                .on_click(cx.listener(move |view, _, window, cx| {
                                    view.cancel(revision, window, cx)
                                })),
                        ),
                );
        } else {
            let mut rows = div()
                .id("shell-command-list")
                .flex()
                .flex_col()
                .gap_2()
                .max_h(px(360.0))
                .overflow_y_scroll();
            for (index, entry) in self.snapshot.entries().iter().enumerate() {
                let Some(baseline) = ShellCmdBaseline::new(&self.snapshot, index) else {
                    continue;
                };
                let edit = baseline.clone();
                let remove = baseline;
                rows = rows.child(
                    div()
                        .id(("shell-command-row", index))
                        .flex()
                        .flex_col()
                        .flex_shrink_0()
                        .min_w(px(0.))
                        .gap_1()
                        .child(Label::new(entry.name.clone()).font_weight(FontWeight::BOLD))
                        .child(Label::new(entry.args.clone()).whitespace_normal())
                        .child(
                            div()
                                .flex()
                                .gap_2()
                                .child(
                                    Button::new(("shell-edit", index))
                                        .label("Edit")
                                        .disabled(self.pending || !self.loaded)
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.start(Some(edit.clone()), revision, window, cx)
                                        })),
                                )
                                .child(
                                    Button::new(("shell-remove", index))
                                        .label("Remove")
                                        .danger()
                                        .disabled(self.pending || !self.loaded)
                                        .on_click(cx.listener(move |view, _, window, cx| {
                                            view.review_remove(remove.clone(), revision, window, cx)
                                        })),
                                ),
                        ),
                );
            }
            body = body.child(Label::new("Saved commands")).child(rows).child(
                div()
                    .flex()
                    .gap_2()
                    .child(
                        Button::new("shell-add")
                            .label("Add Command")
                            .primary()
                            .disabled(self.pending || !self.loaded)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.start(None, revision, window, cx)
                            })),
                    )
                    .child(
                        Button::new("shell-refresh")
                            .label("Refresh")
                            .disabled(self.pending)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.current(revision, window, cx) {
                                    view.run(Operation::Load, window, cx);
                                }
                            })),
                    )
                    .child(
                        Button::new("shell-close")
                            .label("Close")
                            .disabled(self.pending)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                if view.local_current(revision, window, cx)
                                    && !view.editing
                                    && view.removing.is_none()
                                {
                                    view.lease.revoke();
                                    view.advance();
                                    window.close_dialog(cx);
                                }
                            })),
                    ),
            );
        }
        body.children(self.error.as_ref().map(|error| Label::new(error.clone())))
    }
}
