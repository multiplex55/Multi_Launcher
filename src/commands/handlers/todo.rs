use super::headless_gui::{favorite_log, is_external_favorite};
use crate::commands::{
    Command, CommandError, CommandInvocation, CommandOutcome, HeadlessCommandHost, HistoryPolicy,
    PendingQueryPolicy, QueryPolicy, ToastPolicy, TodoCommand, TodoCommandHost,
    TodoCompatibilityKind, VisibilityPolicy,
};

fn apply_done_outcome(outcome: &mut CommandOutcome, invocation: &CommandInvocation, current_query: &str) {
    outcome.search = true;
    outcome.invalidate_results = true;
    outcome.focus = true;
    outcome.pending_query = PendingQueryPolicy::Set(current_query.to_owned());
    let label = invocation.original_action.label.trim_start_matches("[x] ").trim_start_matches("[ ] ");
    outcome.toasts.push(ToastPolicy::Success(format!("Toggled todo {label}")));
}

/// Stock Done post-policy after a separately checked Todo effect succeeds.
pub fn checked_todo_done_outcome(invocation: &CommandInvocation, current_query: &str) -> CommandOutcome {
    let mut outcome = CommandOutcome { history: HistoryPolicy::Record, toasts: vec![ToastPolicy::Launched(invocation.original_action.label.clone())], favorite_log: favorite_log(invocation), ..CommandOutcome::default() };
    apply_done_outcome(&mut outcome, invocation, current_query);
    outcome
}

/// Apply the stock Add policy after a checked write, without executing it again.
pub(crate) fn checked_todo_add_outcome(
    invocation: &CommandInvocation, preserve_command: bool,
    preferences: super::super::LauncherRunPreferences, result: anyhow::Result<()>,
) -> Result<CommandOutcome, CommandError> {
    let Command::Todo(TodoCommand::Add { toast_text, .. }) = &invocation.command else {
        return Err(CommandError::new("launcher", "Invalid checked Todo Add command"));
    };
    let mut outcome = super::headless_gui::handle_checked_headless_effect(
        super::super::LauncherRunPreferences { clear_query_after_run: false, hide_after_run: false, refocus: false },
        invocation, result,
    )?;
    outcome.query = QueryPolicy::Set(if preserve_command { "todo add ".into() } else { String::new() });
    outcome.search = true;
    outcome.invalidate_results = true;
    outcome.focus = true;
    outcome.toasts.push(ToastPolicy::Success(format!("Added todo {toast_text}")));
    if preferences.hide_after_run { outcome.visibility = VisibilityPolicy::Hide; }
    Ok(outcome)
}

/// Apply the stock mutation policy after its checked worker has completed.
pub(crate) fn checked_todo_mutation_outcome(
    invocation: &CommandInvocation, current_query: &str,
    preferences: super::super::LauncherRunPreferences, result: anyhow::Result<()>,
) -> Result<CommandOutcome, CommandError> {
    let Command::Todo(command @ (TodoCommand::Clear | TodoCommand::Remove { .. } | TodoCommand::Done { .. }
        | TodoCommand::SetPriority { .. } | TodoCommand::SetTags { .. })) = &invocation.command else {
        return Err(CommandError::new("launcher", "Invalid checked Todo mutation"));
    };
    if result.is_err() {
        return super::headless_gui::handle_checked_headless_effect(preferences, invocation, result);
    }
    Ok(todo_success_outcome(command, invocation, current_query, false,
        preferences.clear_query_after_run, preferences.hide_after_run, preferences.refocus))
}

pub(crate) fn handle_todo<H>(
    host: &mut H,
    command: &TodoCommand,
    invocation: &CommandInvocation,
) -> Result<CommandOutcome, CommandError>
where
    H: TodoCommandHost + HeadlessCommandHost + ?Sized,
{
    match command {
        // The dialog command is consumed by the simple-dialog handler before this
        // handler. Keeping this arm side-effect free makes direct handler use safe.
        TodoCommand::Dialog => Ok(CommandOutcome::default()),
        TodoCommand::View => {
            host.open_todo_view();
            Ok(CommandOutcome {
                focus: host.launcher_should_refocus(),
                ..CommandOutcome::default()
            })
        }
        TodoCommand::Edit { index } => {
            host.open_todo_editor(*index);
            Ok(CommandOutcome {
                focus: host.launcher_should_refocus(),
                ..CommandOutcome::default()
            })
        }
        TodoCommand::Compatibility {
            kind: TodoCompatibilityKind::Edit,
        } => Ok(CommandOutcome {
            focus: host.launcher_should_refocus(),
            ..CommandOutcome::default()
        }),
        TodoCommand::Add { .. }
        | TodoCommand::SetPriority { .. }
        | TodoCommand::SetTags { .. }
        | TodoCommand::Remove { .. }
        | TodoCommand::Done { .. }
        | TodoCommand::Clear
        | TodoCommand::Export
        | TodoCommand::Compatibility { .. } => execute(host, command, invocation),
    }
}

fn execute<H>(
    host: &mut H,
    command: &TodoCommand,
    invocation: &CommandInvocation,
) -> Result<CommandOutcome, CommandError>
where
    H: TodoCommandHost + HeadlessCommandHost + ?Sized,
{
    let current_query = host.current_query().to_owned();
    host.execute_headless_command(&invocation.command, &invocation.original_action)
        .map_err(|error| {
            let error =
                CommandError::new("launcher", format!("Failed: {error}")).with_gui_failure_policy();
            if is_external_favorite(invocation) {
                error.with_favorite(invocation.original_action.label.clone())
            } else {
                error
            }
        })?;

    Ok(todo_success_outcome(command, invocation, &current_query, host.preserve_command(),
        host.clear_query_after_run(), host.hide_after_run(), host.launcher_should_refocus()))
}

fn todo_success_outcome(
    command: &TodoCommand, invocation: &CommandInvocation, current_query: &str,
    preserve_command: bool, clear_query: bool, hide: bool, refocus: bool,
) -> CommandOutcome {
    let mut outcome = CommandOutcome {
        history: HistoryPolicy::Record,
        toasts: vec![ToastPolicy::Launched(
            invocation.original_action.label.clone(),
        )],
        favorite_log: favorite_log(invocation),
        ..CommandOutcome::default()
    };
    let mut command_changed_query = false;

    match command {
        TodoCommand::Add { toast_text, .. }
        | TodoCommand::Compatibility {
            kind: TodoCompatibilityKind::Add { toast_text },
        } => {
            outcome.query = QueryPolicy::Set(if preserve_command {
                "todo add ".into()
            } else {
                String::new()
            });
            outcome.search = true;
            outcome.invalidate_results = true;
            outcome.focus = true;
            command_changed_query = true;

            outcome
                .toasts
                .push(ToastPolicy::Success(format!("Added todo {toast_text}")));
        }
        TodoCommand::Remove { .. }
        | TodoCommand::Compatibility {
            kind: TodoCompatibilityKind::Remove,
        } => {
            outcome.search = true;
            outcome.invalidate_results = true;
            outcome.focus = true;
            if current_query.starts_with("note list") {
                outcome.pending_query = PendingQueryPolicy::Set(current_query.to_owned());
                command_changed_query = true;
            }
            let label = invocation
                .original_action
                .label
                .strip_prefix("Remove todo ")
                .unwrap_or(&invocation.original_action.label);
            outcome
                .toasts
                .push(ToastPolicy::Success(format!("Removed todo {label}")));
        }
        TodoCommand::Done { .. }
        | TodoCommand::Compatibility {
            kind: TodoCompatibilityKind::Done,
        } => {
            apply_done_outcome(&mut outcome, invocation, current_query);
            command_changed_query = true;
        }
        TodoCommand::SetPriority { .. }
        | TodoCommand::Compatibility {
            kind: TodoCompatibilityKind::SetPriority,
        } => {
            outcome.search = true;
            outcome.invalidate_results = true;
            outcome.focus = true;
            outcome
                .toasts
                .push(ToastPolicy::Success("Updated todo priority".into()));
        }
        TodoCommand::SetTags { .. }
        | TodoCommand::Compatibility {
            kind: TodoCompatibilityKind::SetTags,
        } => {
            outcome.search = true;
            outcome.invalidate_results = true;
            outcome.focus = true;
            outcome
                .toasts
                .push(ToastPolicy::Success("Updated todo tags".into()));
        }
        TodoCommand::Clear => {
            outcome.search = true;
            outcome.invalidate_results = true;
            outcome.focus = true;
            outcome
                .toasts
                .push(ToastPolicy::Success("Cleared completed todos".into()));
        }
        TodoCommand::Export => {}
        TodoCommand::Dialog
        | TodoCommand::View
        | TodoCommand::Edit { .. }
        | TodoCommand::Compatibility {
            kind: TodoCompatibilityKind::Edit,
        } => unreachable!(),
    }

    if clear_query && !command_changed_query {
        outcome.query = QueryPolicy::Set(String::new());
        outcome.search = true;
        outcome.invalidate_results = true;
        outcome.focus = true;
    }
    if hide
        && !matches!(
            command,
            TodoCommand::Done { .. }
                | TodoCommand::Compatibility {
                    kind: TodoCompatibilityKind::Done
                }
        )
    {
        outcome.visibility = VisibilityPolicy::Hide;
    }
    if !outcome.focus
        && outcome.visibility != VisibilityPolicy::Hide
        && refocus
    {
        outcome.focus = true;
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use crate::commands::{ActivationSource, Command, FavoriteLogPolicy};

    #[derive(Default)]
    struct Host {
        query: String,
        preserve: bool,
        clear: bool,
        hide: bool,
        refocus: bool,
        fail: bool,
        executed: usize,
        opened: Vec<String>,
    }

    impl TodoCommandHost for Host {
        fn open_todo_view(&mut self) {
            self.opened.push("view".into());
        }
        fn open_todo_editor(&mut self, index: usize) {
            self.opened.push(format!("edit:{index}"));
        }
    }

    impl HeadlessCommandHost for Host {
        fn execute_headless_command(&mut self, _: &Command, _: &Action) -> anyhow::Result<()> {
            self.executed += 1;
            if self.fail {
                anyhow::bail!("injected failure");
            }
            Ok(())
        }
        fn spawn_headless_command(&mut self, _: Command, _: Action) {}
        fn clear_query_after_run(&self) -> bool {
            self.clear
        }
        fn hide_after_run(&self) -> bool {
            self.hide
        }
        fn preserve_command(&self) -> bool {
            self.preserve
        }
        fn current_query(&self) -> &str {
            &self.query
        }
        fn launcher_should_refocus(&self) -> bool {
            self.refocus
        }
    }

    fn invocation(command: TodoCommand, raw: &str, label: &str) -> CommandInvocation {
        CommandInvocation {
            command: Command::Todo(command),
            original_action: Action {
                label: label.into(),
                desc: "Todo".into(),
                action: raw.into(),
                args: None,
            },
            query_override: None,
            source: ActivationSource::Enter,
        }
    }

    #[test]
    fn checked_add_settles_once_with_stock_policy_and_failure() {
        use crate::commands::LauncherRunPreferences;
        let action = crate::plugins::todo::todo_add_rows("todo add Parity Draft p=high #demo @note:alpha")
            .unwrap().remove(0);
        let command = crate::commands::parse_action(&action).unwrap();
        let invocation = CommandInvocation { command: command.clone(), original_action: action, query_override: None, source: ActivationSource::Enter };
        let Command::Todo(command) = command else { panic!("expected Todo Add"); };
        let mut host = Host { preserve: true, clear: true, hide: true, refocus: true, ..Host::default() };
        let expected = handle_todo(&mut host, &command, &invocation).unwrap();
        let preferences = LauncherRunPreferences { clear_query_after_run: true, hide_after_run: true, refocus: true };
        let actual = checked_todo_add_outcome(&invocation, true, preferences, Ok(())).unwrap();
        assert_eq!(actual, expected);
        assert_eq!(host.executed, 1);
        assert!(checked_todo_add_outcome(&invocation, true, preferences, Err(anyhow::anyhow!("stale"))).is_err());
        let forged = CommandInvocation { command: Command::Todo(TodoCommand::View), ..invocation };
        assert!(checked_todo_add_outcome(&forged, true, preferences, Ok(())).is_err());
    }

    #[test]
    fn checked_mutations_match_stock_without_reexecution() {
        use crate::commands::LauncherRunPreferences;
        let commands = [
            TodoCommand::Clear,
            TodoCommand::Remove { index: 1 },
            TodoCommand::SetPriority { index: 1, priority: 3 },
            TodoCommand::SetTags { index: 1, tags: vec!["work".into()] },
            TodoCommand::Done { index: 1 },
        ];
        for command in commands {
            for query in ["todo list", "note list linked"] {
                for (clear, hide, refocus) in [(false, false, false), (true, true, true)] {
                    let mut invocation = invocation(command.clone(), "todo:witness", "Remove todo Witness");
                    invocation.original_action.desc = "Fav".into();
                    let mut host = Host { query: query.into(), clear, hide, refocus, ..Host::default() };
                    let expected = handle_todo(&mut host, &command, &invocation).unwrap();
                    let preferences = LauncherRunPreferences {
                        clear_query_after_run: clear, hide_after_run: hide, refocus,
                    };
                    let actual = checked_todo_mutation_outcome(&invocation, query, preferences, Ok(())).unwrap();
                    assert_eq!(actual, expected);
                    assert_eq!(host.executed, 1);
                    let error = checked_todo_mutation_outcome(&invocation, query, preferences,
                        Err(anyhow::anyhow!("stale"))).unwrap_err();
                    assert_eq!(error.message, "Failed: stale");
                }
            }
        }
        let invalid = invocation(TodoCommand::View, "todo:view", "View");
        let preferences = LauncherRunPreferences { clear_query_after_run: false, hide_after_run: false, refocus: false };
        assert!(checked_todo_mutation_outcome(&invalid, "", preferences, Ok(())).is_err());
    }

    #[test]
    fn checked_mutation_bus_rejects_mismatched_action_and_unsupported_command() {
        use crate::commands::{CommandBus, LauncherRunPreferences};
        let preferences = LauncherRunPreferences { clear_query_after_run: false, hide_after_run: false, refocus: true };
        let clear = invocation(TodoCommand::Clear, "todo:clear", "Clear completed");
        assert!(CommandBus.complete_checked_todo_mutation(TodoCommand::Clear, &clear.original_action,
            ActivationSource::Enter, "todo list", preferences, Ok(())).is_ok());
        assert!(CommandBus.complete_checked_todo_mutation(TodoCommand::Remove { index: 1 }, &clear.original_action,
            ActivationSource::Enter, "todo list", preferences, Ok(())).is_err());
        assert!(CommandBus.complete_checked_todo_mutation(TodoCommand::Export, &clear.original_action,
            ActivationSource::Enter, "todo list", preferences, Ok(())).is_err());
    }

    #[test]
    fn view_and_edit_use_ui_host_without_headless_execution_or_history() {
        let mut host = Host::default();
        let view = invocation(TodoCommand::View, "todo:view", "View todos");
        let edit = invocation(TodoCommand::Edit { index: 7 }, "todo:edit:7", "Edit todo");
        assert_eq!(
            handle_todo(&mut host, &TodoCommand::View, &view)
                .unwrap()
                .history,
            HistoryPolicy::Skip
        );
        assert_eq!(
            handle_todo(&mut host, &TodoCommand::Edit { index: 7 }, &edit)
                .unwrap()
                .history,
            HistoryPolicy::Skip
        );
        assert_eq!(host.opened, ["view", "edit:7"]);
        assert_eq!(host.executed, 0);
    }

    #[test]
    fn add_preserves_prefix_and_applies_generic_history() {
        let command = TodoCommand::Add {
            text: "ship|it".into(),
            priority: 3,
            tags: vec!["work".into()],
            refs: Vec::new(),
            toast_text: "ship".into(),
        };
        let invocation = invocation(command.clone(), "todo:add:ship|3|work", "Add todo");
        let mut host = Host {
            query: "todo add ship".into(),
            preserve: true,
            hide: true,
            ..Host::default()
        };
        let outcome = handle_todo(&mut host, &command, &invocation).unwrap();
        assert_eq!(outcome.query, QueryPolicy::Set("todo add ".into()));
        assert!(outcome.search && outcome.invalidate_results && outcome.focus);
        assert_eq!(outcome.visibility, VisibilityPolicy::Hide);
        assert_eq!(outcome.history, HistoryPolicy::Record);
        assert_eq!(
            outcome.toasts,
            vec![
                ToastPolicy::Launched("Add todo".into()),
                ToastPolicy::Success("Added todo ship".into()),
            ]
        );
    }

    #[test]
    fn encoded_add_uses_canonical_typed_compatibility_toast_text() {
        let payload = crate::plugins::todo::TodoAddActionPayload {
            text: "ship | release".into(),
            priority: 4,
            tags: vec!["team,alpha".into()],
            refs: Vec::new(),
        };
        let encoded = crate::plugins::todo::encode_todo_add_action_payload(&payload).unwrap();
        let raw = format!("todo:add:{encoded}");
        let parsed = crate::commands::parse_action(&Action {
            label: "Add encoded todo".into(),
            desc: "Todo".into(),
            action: raw.clone(),
            args: None,
        })
        .unwrap();
        let Command::Todo(command) = parsed else {
            panic!("expected typed Todo command");
        };
        let invocation = invocation(command.clone(), &raw, "Add encoded todo");
        let mut host = Host::default();
        let outcome = handle_todo(&mut host, &command, &invocation).unwrap();
        assert_eq!(
            outcome.toasts.last(),
            Some(&ToastPolicy::Success(format!("Added todo {encoded}")))
        );
        assert_eq!(host.executed, 1);
    }
    #[test]
    fn malformed_todo_compatibility_preserves_claim_and_success_post_policy() {
        let mut host = Host {
            query: "note list linked".into(),
            preserve: true,
            hide: true,
            refocus: true,
            ..Host::default()
        };
        let remove = TodoCommand::Compatibility {
            kind: TodoCompatibilityKind::Remove,
        };
        let outcome = handle_todo(
            &mut host,
            &remove,
            &invocation(remove.clone(), "todo:remove:bad", "Remove todo Broken"),
        )
        .unwrap();
        assert_eq!(host.executed, 1);
        assert!(outcome.search && outcome.invalidate_results && outcome.focus);
        assert_eq!(
            outcome.pending_query,
            PendingQueryPolicy::Set("note list linked".into())
        );
        assert_eq!(outcome.visibility, VisibilityPolicy::Hide);
        assert_eq!(
            outcome.toasts.last(),
            Some(&ToastPolicy::Success("Removed todo Broken".into()))
        );

        let add = TodoCommand::Compatibility {
            kind: TodoCompatibilityKind::Add {
                toast_text: "broken".into(),
            },
        };
        let outcome = handle_todo(
            &mut host,
            &add,
            &invocation(add.clone(), "todo:add:broken", "Add broken"),
        )
        .unwrap();
        assert_eq!(outcome.query, QueryPolicy::Set("todo add ".into()));
        assert_eq!(
            outcome.toasts.last(),
            Some(&ToastPolicy::Success("Added todo broken".into()))
        );

        let edit = TodoCommand::Compatibility {
            kind: TodoCompatibilityKind::Edit,
        };
        let outcome = handle_todo(
            &mut host,
            &edit,
            &invocation(edit.clone(), "todo:edit:bad", "Edit broken"),
        )
        .unwrap();
        assert_eq!(host.executed, 2, "malformed edit remains a claimed no-op");
        assert!(outcome.focus);
        assert_eq!(outcome.history, HistoryPolicy::Skip);
    }

    #[test]
    fn malformed_todo_failure_skips_success_post_policy() {
        let command = TodoCommand::Compatibility {
            kind: TodoCompatibilityKind::SetPriority,
        };
        let mut host = Host {
            query: "todo priority".into(),
            clear: true,
            hide: true,
            fail: true,
            ..Host::default()
        };
        let error = handle_todo(
            &mut host,
            &command,
            &invocation(command.clone(), "todo:pset:bad", "Broken priority"),
        )
        .unwrap_err();
        assert_eq!(error.message, "Failed: injected failure");
        assert!(error.toast && error.refocus);
    }
    #[test]
    fn done_preserves_current_query_as_pending_and_is_hide_exempt() {
        let command = TodoCommand::Done { index: 2 };
        let invocation = invocation(command.clone(), "todo:done:2", "[ ] Ship it");
        let mut host = Host {
            query: "todo list".into(),
            clear: true,
            hide: true,
            ..Host::default()
        };
        let outcome = handle_todo(&mut host, &command, &invocation).unwrap();
        assert_eq!(outcome, checked_todo_done_outcome(&invocation, "todo list"));
        assert_eq!(outcome.query, QueryPolicy::Keep);
        assert_eq!(
            outcome.pending_query,
            PendingQueryPolicy::Set("todo list".into())
        );
        assert_eq!(outcome.visibility, VisibilityPolicy::Keep);
        assert_eq!(
            outcome.toasts.last(),
            Some(&ToastPolicy::Success("Toggled todo Ship it".into()))
        );
    }

    #[test]
    fn note_list_remove_preserves_pending_query_but_other_remove_obeys_clear() {
        let command = TodoCommand::Remove { index: 1 };
        let invocation = invocation(command.clone(), "todo:remove:1", "Remove todo Old task");
        let mut note_host = Host {
            query: "note list alpha".into(),
            clear: true,
            ..Host::default()
        };
        let note_outcome = handle_todo(&mut note_host, &command, &invocation).unwrap();
        assert_eq!(note_outcome.query, QueryPolicy::Keep);
        assert_eq!(
            note_outcome.pending_query,
            PendingQueryPolicy::Set("note list alpha".into())
        );

        let mut todo_host = Host {
            query: "todo remove".into(),
            clear: true,
            ..Host::default()
        };
        let todo_outcome = handle_todo(&mut todo_host, &command, &invocation).unwrap();
        assert_eq!(todo_outcome.query, QueryPolicy::Set(String::new()));
        assert_eq!(todo_outcome.pending_query, PendingQueryPolicy::Keep);
        assert_eq!(
            todo_outcome.toasts.last(),
            Some(&ToastPolicy::Success("Removed todo Old task".into()))
        );
    }

    #[test]
    fn priority_tags_clear_and_export_keep_exact_success_policy() {
        let cases = [
            (
                TodoCommand::SetPriority {
                    index: 1,
                    priority: 4,
                },
                Some("Updated todo priority"),
                true,
            ),
            (
                TodoCommand::SetTags {
                    index: 1,
                    tags: vec!["work".into()],
                },
                Some("Updated todo tags"),
                true,
            ),
            (TodoCommand::Clear, Some("Cleared completed todos"), true),
            (TodoCommand::Export, None, false),
        ];
        let mut host = Host::default();
        for (command, specific_toast, refreshes_results) in cases {
            let invocation = invocation(command.clone(), "typed", "Todo action");
            let outcome = handle_todo(&mut host, &command, &invocation).unwrap();
            assert_eq!(outcome.history, HistoryPolicy::Record);
            assert_eq!(outcome.search, refreshes_results);
            assert_eq!(outcome.invalidate_results, refreshes_results);
            assert_eq!(
                outcome.toasts.first(),
                Some(&ToastPolicy::Launched("Todo action".into()))
            );
            match specific_toast {
                Some(message) => assert_eq!(
                    outcome.toasts.last(),
                    Some(&ToastPolicy::Success(message.into()))
                ),
                None => assert_eq!(outcome.toasts.len(), 1),
            }
        }
        assert_eq!(host.executed, 4);
    }
    #[test]
    fn failures_skip_success_policy() {
        let command = TodoCommand::Clear;
        let invocation = invocation(command.clone(), "todo:clear", "Clear todos");
        let mut host = Host {
            fail: true,
            clear: true,
            hide: true,
            refocus: true,
            ..Host::default()
        };
        let error = handle_todo(&mut host, &command, &invocation).unwrap_err();
        assert_eq!(error.message, "Failed: injected failure");
        assert!(error.toast && error.refocus);
    }

    #[test]
    fn favorite_metadata_is_retained_for_todo_execution() {
        let command = TodoCommand::Export;
        let mut invocation = invocation(command.clone(), "todo:export", "Export");
        invocation.original_action.desc = "Fav".into();
        let mut host = Host::default();
        let outcome = handle_todo(&mut host, &command, &invocation).unwrap();
        assert_eq!(
            outcome.favorite_log,
            FavoriteLogPolicy::Ran {
                label: "Export".into(),
                command: "todo:export".into(),
            }
        );
    }
}
