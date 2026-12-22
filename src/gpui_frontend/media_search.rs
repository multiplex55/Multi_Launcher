//! Media Search uses the stock provider and the shared typed media executor.

use std::collections::{HashMap, HashSet};

use multi_launcher::{
    actions::Action,
    commands::{ActivationSource, Command, CommandBus, CommandError, CommandInvocation, CommandOutcome,
        LauncherRunPreferences, MediaCommand, parse_action},
    plugins::media::MediaPlugin,
    settings::PluginMembershipTarget,
};

fn membership_enabled(enabled: Option<&HashSet<String>>, pending: Option<PluginMembershipTarget>) -> bool {
    pending != Some(PluginMembershipTarget::Media)
        && enabled.is_none_or(|enabled| enabled.contains(PluginMembershipTarget::Media.id()))
}

impl super::RootWindow {
    pub(super) fn media_direct_current(&self, query: &str, action: &Action) -> bool {
        membership_enabled(self.enabled_plugins.as_ref(), self.plugin_membership_pending)
            && provider_is_current(query, action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }
}

pub(super) fn dashboard_query(command: MediaCommand) -> &'static str {
    match command {
        MediaCommand::Play => "media play",
        MediaCommand::Pause => "media pause",
        MediaCommand::Previous => "media prev",
        MediaCommand::Next => "media next",
    }
}

pub(super) fn dashboard_action(command: MediaCommand) -> Action {
    let op = dashboard_query(command).strip_prefix("media ").unwrap_or_default();
    Action { label: format!("Media {op}"), desc: "Media".into(), action: format!("media:{op}"), args: None }
}

/// Validate the stock card action before entering the shared media executor.
pub(super) fn execute_dashboard_checked(command: MediaCommand, action: &Action,
    execute: impl FnOnce(MediaCommand) -> anyhow::Result<()>) -> anyhow::Result<()> {
    anyhow::ensure!(*action == dashboard_action(command)
        && parse_action(action).ok() == Some(Command::Media(command))
        && provider_is_current(dashboard_query(command), action, None, None),
        "The Dashboard Media action changed.");
    execute(command)
}

pub(super) fn provider_is_current(
    query: &str,
    action: &Action,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    super::search_providers::search_routed(
        [&MediaPlugin as &dyn multi_launcher::plugin::Plugin], query, enabled, caps,
    )
    .iter()
    .any(|(name, row)| name == "media" && row == action)
        && action.args.is_none()
        && matches!(parse_action(action), Ok(Command::Media(_)))
}

/// Called synchronously after the host has admitted the current native owner,
/// Search generation and restart permit. The injected executor is invoked once.
pub(super) fn execute_checked(
    query: &str,
    invocation: &CommandInvocation,
    enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>,
    preferences: LauncherRunPreferences,
    execute: impl FnOnce(MediaCommand, &Action) -> anyhow::Result<()>,
) -> Result<CommandOutcome, CommandError> {
    let Command::Media(command) = invocation.command else {
        return Err(CommandError::new("launcher", "The selected action is not a Media Search action."));
    };
    if !matches!(invocation.source, ActivationSource::Click | ActivationSource::Enter)
        || !provider_is_current(query, &invocation.original_action, enabled, caps)
        || parse_action(&invocation.original_action).ok() != Some(Command::Media(command))
    {
        return Err(CommandError::new("launcher", "The Media action is no longer available for this Search query."));
    }
    let result = execute(command, &invocation.original_action);
    CommandBus.complete_checked_media_search_action(
        command, &invocation.original_action, invocation.source, preferences, result,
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

    #[::core::prelude::v1::test]
    fn media_membership_fences_only_direct_search() {
        let canonical = HashSet::from(["media".to_owned(), "omni_search".to_owned(), "notes".to_owned()]);
        let action = dashboard_action(MediaCommand::Play);
        assert!(membership_enabled(Some(&canonical), None));
        assert!(!membership_enabled(Some(&canonical), Some(PluginMembershipTarget::Media)));
        assert!(membership_enabled(Some(&canonical), Some(PluginMembershipTarget::Notes)));
        assert!(!membership_enabled(None, Some(PluginMembershipTarget::Media)));
        assert!(!membership_enabled(Some(&HashSet::new()), None));
        assert!(membership_enabled(Some(&canonical), None));
        assert!(provider_is_current("media play", &action, Some(&canonical), None));
        assert!(execute_dashboard_checked(MediaCommand::Play, &action, |_| Ok(())).is_ok());
    }

    #[test]
    fn installed_media_matches_stock_and_respects_gates() {
        let providers = super::super::search_providers::InstalledLauncherProviders::test_without_persisted_providers();
        let enabled = HashSet::from(["media".to_owned()]);
        let caps = HashMap::from([("media".to_owned(), Vec::new())]);
        for query in ["media", "media p", "media play", "media pause", "media next", "media prev"] {
            let expected = MediaPlugin.search(query);
            let rows = super::super::search_providers::search_routed(providers.plugins(), query, Some(&enabled), None);
            assert_eq!(rows.into_iter().map(|(_, action)| action).collect::<Vec<_>>(), expected);
            assert!(super::super::search_providers::search_routed(providers.plugins(), query, Some(&HashSet::new()), None).is_empty());
            assert!(super::super::search_providers::search_routed(providers.plugins(), query, Some(&enabled), Some(&caps)).is_empty());
        }
        assert_eq!(MediaPlugin.commands().len(), 4);
    }

    #[test]
    fn dashboard_media_uses_exact_stock_actions_without_search_membership() {
        let calls = Cell::new(0);
        for command in [MediaCommand::Play, MediaCommand::Pause, MediaCommand::Previous, MediaCommand::Next] {
            let action = dashboard_action(command);
            assert!(MediaPlugin.search(dashboard_query(command)).contains(&action));
            assert!(execute_dashboard_checked(command, &action, |actual| {
                assert_eq!(actual, command);
                calls.set(calls.get() + 1);
                Ok(())
            }).is_ok());
            let mut forged = action;
            forged.label.push('!');
            assert!(execute_dashboard_checked(command, &forged, |_| panic!("forged")).is_err());
        }
        assert_eq!(calls.get(), 4);
        assert!(execute_dashboard_checked(MediaCommand::Play, &dashboard_action(MediaCommand::Play),
            |_| Err(anyhow::anyhow!("failed"))).is_err());
    }

    #[test]
    fn checked_media_dispatch_is_exact_and_runs_once_even_on_failure() {
        let calls = Cell::new(0);
        let enabled = HashSet::from(["media".to_owned()]);
        let caps = HashMap::from([("media".to_owned(), Vec::new())]);
        for (action, command) in MediaPlugin.search("media").into_iter().zip([
            MediaCommand::Play, MediaCommand::Pause, MediaCommand::Next, MediaCommand::Previous,
        ]) {
            let invocation = invocation(action.clone());
            let result = execute_checked("media", &invocation, Some(&enabled), None, preferences(), |actual, _| {
                assert_eq!(actual, command);
                calls.set(calls.get() + 1);
                Ok(())
            });
            assert!(result.is_ok());
            assert!(execute_checked("media invalid", &invocation, Some(&enabled), None, preferences(), |_, _| panic!("stale")).is_err());
            assert!(execute_checked("media", &invocation, Some(&HashSet::new()), None, preferences(), |_, _| panic!("disabled")).is_err());
            assert!(execute_checked("media", &invocation, Some(&enabled), Some(&caps), preferences(), |_, _| panic!("capability")).is_err());
            let mut forged = invocation.clone();
            forged.original_action.label.push('!');
            assert!(execute_checked("media", &forged, Some(&enabled), None, preferences(), |_, _| panic!("forged")).is_err());
        }
        assert_eq!(calls.get(), 4);
        let invocation = invocation(MediaPlugin.search("media play").remove(0));
        assert!(execute_checked("media play", &invocation, None, None, preferences(), |_, _| {
            calls.set(calls.get() + 1);
            Err(anyhow::anyhow!("media failed"))
        }).unwrap_err().to_string().contains("media failed"));
        assert_eq!(calls.get(), 5);
    }
}
