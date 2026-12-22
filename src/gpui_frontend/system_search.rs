//! Exact stock System search actions. Effects require a fresh caller-owned guard.
use super::*;
use multi_launcher::{commands::SystemCommand, plugin::Plugin, plugins::system::SystemPlugin};
use multi_launcher::settings::PluginMembershipTarget;

fn membership_enabled(enabled: Option<&HashSet<String>>, pending: Option<PluginMembershipTarget>) -> bool {
    pending != Some(PluginMembershipTarget::System)
        && enabled.is_none_or(|set| set.contains(PluginMembershipTarget::System.id()))
}

impl RootWindow {
    pub(super) fn system_membership_enabled(&self) -> bool {
        membership_enabled(self.enabled_plugins.as_ref(), self.plugin_membership_pending)
    }

    pub(super) fn system_direct_current(&self, query: &str, action: &Action) -> Option<SystemCommand> {
        if !self.system_membership_enabled() { return None; }
        current_row(query, action, self.enabled_plugins.as_ref(), self.enabled_capabilities.as_ref())
    }
}

pub(super) fn visibility_pending(visibility: &RootVisibility) -> bool {
    #[cfg(windows)]
    { visibility.has_current_visibility_request() }
    #[cfg(not(windows))]
    { let _ = visibility; false }
}

pub(super) struct Provider;
impl Plugin for Provider {
    fn name(&self) -> &str { SystemPlugin.name() }
    fn description(&self) -> &str { SystemPlugin.description() }
    fn capabilities(&self) -> &[&str] { SystemPlugin.capabilities() }
    fn query_prefixes(&self) -> &[&str] { &["sys"] }
    fn commands(&self) -> Vec<Action> { SystemPlugin.commands() }
    fn search(&self, query: &str) -> Vec<Action> {
        let Some(rest) = multi_launcher::common::strip_prefix_ci(query.trim(), "sys") else { return Vec::new(); };
        if !rest.is_empty() && !rest.starts_with(char::is_whitespace) { return Vec::new(); }
        SystemPlugin.search(query).into_iter().filter(|a| typed(a).is_some()).collect()
    }
}

fn typed(action: &Action) -> Option<SystemCommand> {
    if action.args.is_some() { return None; }
    match parse_action(action).ok()? {
        Command::System(command @ (SystemCommand::Shutdown | SystemCommand::Reboot | SystemCommand::Lock | SystemCommand::Logoff)) => Some(command),
        _ => None,
    }
}

pub(super) fn current_row(query: &str, action: &Action, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> Option<SystemCommand> {
    let command = typed(action)?;
    search_providers::search_routed([&Provider as &dyn Plugin], query, enabled, caps)
        .into_iter().any(|(name, row)| name == "system" && row == *action).then_some(command)
}

pub(super) fn current_activation(origin: LauncherResultActivationOrigin, source: ActivationSource, query: &str, result: &LauncherSearchResult, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>) -> Option<SystemCommand> {
    if !matches!((origin, source), (LauncherResultActivationOrigin::DeferredSearchEnter, ActivationSource::Enter) | (LauncherResultActivationOrigin::ResultWidget, ActivationSource::Click | ActivationSource::Enter))
        || !matches!(&result.origin, LauncherResultOrigin::Provider(name) if name == "system") { return None; }
    current_row(query, &result.action, enabled, caps)
}

pub(super) fn execute_with(command: &SystemCommand, current: impl FnOnce() -> bool, effect: impl FnOnce(&str) -> anyhow::Result<()>) -> anyhow::Result<()> {
    let name = match command {
        SystemCommand::Shutdown => "shutdown", SystemCommand::Reboot => "reboot",
        SystemCommand::Lock => "lock", SystemCommand::Logoff => "logoff",
        _ => anyhow::bail!("Unsupported System action"),
    };
    anyhow::ensure!(current(), "System action is no longer current");
    effect(name)
}

pub(super) fn execute(command: &SystemCommand, current: impl FnOnce() -> bool) -> anyhow::Result<()> {
    execute_with(command, current, multi_launcher::actions::system::run_system)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn system_membership_fences_only_direct_search() {
        let canonical = HashSet::from(["system".to_owned(), "sysinfo".to_owned()]);
        assert!(membership_enabled(Some(&canonical), None));
        assert!(!membership_enabled(Some(&canonical), Some(PluginMembershipTarget::System)));
        assert!(!membership_enabled(None, Some(PluginMembershipTarget::System)));
        assert!(membership_enabled(Some(&canonical), Some(PluginMembershipTarget::SysInfo)));
        assert!(!membership_enabled(Some(&HashSet::new()), None));
        let effective = plugin_editor::effective_membership(Some(&canonical), Some(PluginMembershipTarget::System)).unwrap();
        let rows = Provider.search("sys");
        assert_eq!(rows.len(), 4);
        for row in rows {
            assert!(current_row("sys", &row, Some(effective.as_ref()), None).is_none());
            assert!(current_row("sys", &row, Some(&canonical), None).is_some());
        }
    }
    #[::core::prelude::v1::test]
    fn exact_stock_and_guarded_effects() {
        let rows = Provider.search("sys");
        assert_eq!(rows.len(), 4);
        assert!(Provider.search("system").is_empty());
        assert!(current_row("sys lock", &rows[2], None, None).is_some());
        assert!(current_row("sys reboot", &rows[2], None, None).is_none());
        assert!(current_row("sys lock", &rows[2], Some(&HashSet::new()), None).is_none());
        assert!(current_row("sys lock", &rows[2], None, Some(&HashMap::from([("system".into(), vec![])]))).is_none());
        let mut forged = rows[2].clone(); forged.label.push('!');
        assert!(current_row("sys lock", &forged, None, None).is_none());
        assert!(execute_with(&SystemCommand::Lock, || false, |_| panic!("stale")).is_err());
        assert!(execute_with(&SystemCommand::ProcessKill(1), || true, |_| panic!("unsupported")).is_err());
        execute_with(&SystemCommand::Reboot, || true, |name| { assert_eq!(name, "reboot"); Ok(()) }).unwrap();
        for (command, expected) in [(SystemCommand::Shutdown, "shutdown"), (SystemCommand::Reboot, "reboot"),
            (SystemCommand::Lock, "lock"), (SystemCommand::Logoff, "logoff")] {
            assert!(execute_with(&command, || true, |name| {
                assert_eq!(name, expected);
                anyhow::bail!("fixture failure")
            }).is_err());
        }
    }
}
