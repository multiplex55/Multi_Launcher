//! Task Manager Search admits only the exact stock provider row.

use std::collections::{HashMap, HashSet};

use multi_launcher::{
    actions::Action,
    commands::{ActivationSource, Command, CommandBus, CommandError, CommandInvocation, CommandOutcome,
        LauncherRunPreferences, ShellCommand, parse_action},
    plugins::task_manager::TaskManagerPlugin,
    settings::PluginMembershipTarget,
};

fn membership_enabled(enabled: Option<&HashSet<String>>, pending: Option<PluginMembershipTarget>) -> bool {
    pending != Some(PluginMembershipTarget::TaskManager)
        && enabled.is_none_or(|set| set.contains(PluginMembershipTarget::TaskManager.id()))
}

impl super::RootWindow {
    pub(super) fn task_manager_membership_enabled(&self) -> bool {
        membership_enabled(self.enabled_plugins.as_ref(), self.plugin_membership_pending)
    }

    pub(super) fn task_manager_direct_current(&self, query: &str, action: &Action) -> bool {
        self.task_manager_membership_enabled()
            && provider_is_current(query, action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }
}

pub(super) fn provider_is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    super::search_providers::search_routed(
        [&TaskManagerPlugin as &dyn multi_launcher::plugin::Plugin], query, enabled, caps,
    )
    .iter()
    .any(|(name, row)| name == "task_manager" && row == action)
        && action.args.is_none()
        && matches!(parse_action(action), Ok(Command::Shell(ShellCommand::TaskManager)))
}

/// The caller owns native, generation, input and restart admission. The executor
/// claims the one-shot effect immediately before the fixed launch.
pub(super) fn execute_checked(
    query: &str,
    invocation: &CommandInvocation,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
    preferences: LauncherRunPreferences,
    execute: impl FnOnce() -> anyhow::Result<()>,
) -> Result<CommandOutcome, CommandError> {
    if invocation.command != Command::Shell(ShellCommand::TaskManager)
        || !matches!(invocation.source, ActivationSource::Click | ActivationSource::Enter)
        || !provider_is_current(query, &invocation.original_action, enabled, caps)
    {
        return Err(CommandError::new("launcher", "The Task Manager action is no longer available for this Search query."));
    }
    CommandBus.complete_checked_task_manager_search_action(
        &invocation.original_action, invocation.source, preferences, execute(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::plugin::Plugin;
    use std::cell::Cell;

    fn invocation(action: Action) -> CommandInvocation {
        CommandInvocation {
            command: parse_action(&action).unwrap(), original_action: action,
            query_override: None, source: ActivationSource::Enter,
        }
    }

    fn preferences() -> LauncherRunPreferences {
        LauncherRunPreferences { clear_query_after_run: true, hide_after_run: false, refocus: true }
    }

    #[test]
    fn task_manager_membership_fences_only_its_direct_row() {
        let enabled = HashSet::from(["task_manager".to_owned(), "system".to_owned()]);
        let empty = HashSet::new();
        let row = TaskManagerPlugin.search("tm").remove(0);
        let current = |members, pending| {
            membership_enabled(members, pending) && provider_is_current("tm", &row, members, None)
        };
        assert!(current(Some(&enabled), None));
        assert!(!current(Some(&enabled), Some(PluginMembershipTarget::TaskManager)));
        assert!(current(Some(&enabled), Some(PluginMembershipTarget::System)));
        assert!(!current(None, Some(PluginMembershipTarget::TaskManager)));
        assert!(!current(Some(&empty), None));
        assert!(current(Some(&enabled), None));
    }

    #[test]
    fn stock_task_manager_rows_obey_routing_and_gates() {
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["task_manager".to_owned()]);
        let caps = HashMap::from([("task_manager".to_owned(), Vec::new())]);
        for query in ["tm", "TM", "  tm", "tm extra"] {
            let expected = TaskManagerPlugin.search(query);
            let rows = super::super::search_providers::search_routed(providers.plugins(), query, Some(&enabled), None);
            let actual = rows.into_iter().filter(|(name, _)| name == "task_manager").map(|(_, action)| action).collect::<Vec<_>>();
            assert_eq!(actual, expected);
            assert!(provider_is_current(query, &expected[0], Some(&enabled), None));
            assert!(!provider_is_current(query, &expected[0], Some(&HashSet::new()), None));
            assert!(!provider_is_current(query, &expected[0], Some(&enabled), Some(&caps)));
        }
        assert!(!provider_is_current("other", &TaskManagerPlugin.search("tm")[0], None, None));
        assert_eq!(TaskManagerPlugin.commands().len(), 1);
    }

    #[test]
    fn checked_task_manager_rejects_forgery_and_settles_one_effect_even_on_failure() {
        let calls = Cell::new(0);
        let invocation = invocation(TaskManagerPlugin.search("tm").remove(0));
        assert!(execute_checked("tm", &invocation, None, None, preferences(), || {
            calls.set(calls.get() + 1);
            Ok(())
        }).is_ok());
        assert!(execute_checked("tm", &invocation, None, None, preferences(), || {
            calls.set(calls.get() + 1);
            Err(anyhow::anyhow!("launch failed"))
        }).unwrap_err().to_string().contains("launch failed"));
        assert!(execute_checked("other", &invocation, None, None, preferences(), || panic!("stale")).is_err());
        assert!(execute_checked("tm", &invocation, Some(&HashSet::new()), None, preferences(), || panic!("disabled")).is_err());
        for field in 0..4 {
            let mut forged = invocation.clone();
            match field {
                0 => forged.original_action.label.push('!'),
                1 => forged.original_action.action = "shell:taskmgr & other".into(),
                2 => forged.original_action.args = Some(String::new()),
                _ => forged.source = ActivationSource::Macro,
            }
            assert!(execute_checked("tm", &forged, None, None, preferences(), || panic!("forged")).is_err());
        }
        assert_eq!(calls.get(), 2);
    }
}
