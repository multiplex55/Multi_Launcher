//! Saved shell command editor. Execution remains owned by the shell plugin.
use super::*;
use multi_launcher::plugins::shell::{self, ShellCmdBaseline, ShellCmdEntry, ShellCmdSnapshot};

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

#[cfg(test)]
mod tests {
    use super::{OperationLease, local_interaction_current, preserve_original};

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
}

impl Origin {
    fn current(&self) -> bool {
        !self.admission.is_fenced()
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
    focus: FocusHandle,
    window: &mut Window,
    cx: &mut Context<RootWindow>,
) {
    let revision = visibility.request_revision.load(Ordering::Acquire);
    let origin = Origin {
        native,
        visibility,
        admission,
        revision,
    };
    if window.has_active_dialog(cx) || !window.is_window_active() || !origin.current() {
        return;
    }
    let name = cx.new(|cx| InputState::new(window, cx));
    let args = cx.new(|cx| TextareaState::new(window, cx).auto_grow(6, 12));
    let view = cx.new(|cx| Editor {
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
        if entry.name.trim().is_empty() || entry.args.trim().is_empty() {
            self.error = Some("Both fields required".into());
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
        self.advance();
        let lease = self.lease.clone();
        let ticket = mutating.then(|| lease.issue());
        self.pending = true;
        self.error = None;
        let origin = self.origin.clone();
        let host = window.window_handle();
        let task = cx.background_executor().spawn(async move {
            let _permit = permit;
            match operation {
                Operation::Load => shell::load_shell_cmd_snapshot(shell::SHELL_CMDS_FILE),
                Operation::Apply(baseline, replacement) => shell::apply_shell_cmd_edit_checked(
                    shell::SHELL_CMDS_FILE,
                    baseline.as_ref(),
                    replacement,
                    || ticket.is_some_and(|ticket| lease.current(ticket)) && origin.current(),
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
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(CheckboxIndicator::new().checked(autocomplete))
                                .child(Label::new("Suggest in autocomplete")),
                        ),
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
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(CheckboxIndicator::new().checked(keep_open))
                                .child(Label::new("Keep command prompt open after run")),
                        ),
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
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(Label::new(entry.name.clone()))
                        .child(Label::new(entry.args.clone()))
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
