//! Stock Keys Search and its invocation-scoped external destination.

use std::collections::{HashMap, HashSet};

use multi_launcher::{
    actions::Action,
    active_window::ExternalForegroundWindow,
    commands::{ActivationSource, Command, CommandBus, CommandError, CommandInvocation, CommandOutcome,
        LauncherRunPreferences, SystemCommand, parse_action},
    plugins::keys::KeysPlugin,
    window_catalog::{WindowNativeIdentity, native_window_identity, process_creation_filetime},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Target {
    native: WindowNativeIdentity,
    birth: u64,
}

impl Target {
    /// Capture while the external application still owns foreground, before reveal.
    pub(super) fn capture(origin: &ExternalForegroundWindow) -> Option<Self> {
        let (hwnd, pid, tid) = origin.identity();
        if pid == std::process::id() { return None; }
        let native = WindowNativeIdentity { hwnd, pid, tid };
        if native_window_identity(hwnd) != Some(native) { return None; }
        let birth = process_creation_filetime(pid)?;
        let target = Self { native, birth };
        target.live().then_some(target)
    }

    fn live(self) -> bool {
        native_window_identity(self.native.hwnd) == Some(self.native)
            && process_creation_filetime(self.native.pid) == Some(self.birth)
    }

    pub(super) fn identity(self) -> super::ForegroundIdentity {
        super::ForegroundIdentity { hwnd: self.native.hwnd, process_id: self.native.pid, thread_id: self.native.tid }
    }

    pub(super) fn is_foreground(self) -> bool {
        self.live() && super::current_foreground_identity() == Some(self.identity())
    }

    /// One guarded native handoff. Never substitute the current foreground window.
    pub(super) fn handoff(
        self, before: impl Fn() -> bool, after: impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        checked_handoff(before, after, || self.live(), || {
            super::activate_native_window(super::NativeWindow { identity: self.identity() })
                .map_err(anyhow::Error::msg)
        }, || self.is_foreground())
    }
}

fn checked_handoff(
    before: impl Fn() -> bool, after: impl Fn() -> bool, live: impl Fn() -> bool,
    activate: impl FnOnce() -> anyhow::Result<()>, foreground: impl Fn() -> bool,
) -> anyhow::Result<()> {
    anyhow::ensure!(before() && live() && before(), "The original Keys target is no longer available.");
    activate()?;
    anyhow::ensure!(after() && live() && foreground(), "Windows did not restore the original Keys target.");
    Ok(())
}

pub(super) fn provider_is_current(
    query: &str, action: &Action, enabled: Option<&HashSet<String>>, caps: Option<&HashMap<String, Vec<String>>>,
) -> bool {
    super::search_providers::search_routed(
        [&KeysPlugin as &dyn multi_launcher::plugin::Plugin], query, enabled, caps,
    ).iter().any(|(name, row)| name == "keys" && row == action)
        && action.args.is_none()
        && matches!(parse_action(action), Ok(Command::System(SystemCommand::Keys(ref spec))) if !spec.is_empty())
}

pub(super) fn execute_checked(
    query: &str, invocation: &CommandInvocation, enabled: Option<&HashSet<String>>,
    caps: Option<&HashMap<String, Vec<String>>>, preferences: LauncherRunPreferences,
    execute: impl FnOnce(&str, &Action) -> anyhow::Result<()>,
) -> Result<CommandOutcome, CommandError> {
    let Command::System(SystemCommand::Keys(ref spec)) = invocation.command else {
        return Err(CommandError::new("launcher", "The selected action is not a Keys Search action."));
    };
    if !matches!(invocation.source, ActivationSource::Click | ActivationSource::Enter)
        || !provider_is_current(query, &invocation.original_action, enabled, caps)
        || parse_action(&invocation.original_action).ok().as_ref() != Some(&invocation.command)
    {
        return Err(CommandError::new("launcher", "The Keys action is no longer available for this Search query."));
    }
    let result = execute(spec, &invocation.original_action);
    CommandBus.complete_checked_keys_search_action(spec, query, &invocation.original_action, invocation.source, preferences, result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::plugin::Plugin;
    use std::cell::Cell;

    fn preferences() -> LauncherRunPreferences {
        LauncherRunPreferences { clear_query_after_run: true, hide_after_run: false, refocus: true }
    }

    #[::core::prelude::v1::test]
    fn handoff_requires_live_original_and_verified_foreground() {
        let calls = Cell::new(0);
        let activate = || { calls.set(calls.get() + 1); Ok(()) };
        assert!(checked_handoff(|| false, || true, || true, activate, || true).is_err());
        assert!(checked_handoff(|| true, || true, || false, activate, || true).is_err());
        assert_eq!(calls.get(), 0);
        assert!(checked_handoff(|| true, || true, || true, activate, || false).is_err());
        assert!(checked_handoff(|| true, || false, || true, activate, || true).is_err());
        assert!(checked_handoff(|| true, || true, || true, activate, || true).is_ok());
        assert_eq!(calls.get(), 3);
    }

    fn invocation(action: Action) -> CommandInvocation {
        CommandInvocation { command: parse_action(&action).unwrap(), original_action: action,
            query_override: None, source: ActivationSource::Enter }
    }

    #[::core::prelude::v1::test]
    fn stock_hints_aliases_and_unicode_are_preserved() {
        let hints = KeysPlugin.search("keys");
        assert_eq!(hints[0].action, "query:keys ");
        assert!(!provider_is_current("keys", &hints[0], None, None));
        for query in ["key Ctrl+W", "KEYS text:你好 🦀", "keys Ctrl+Shift+T, Enter"] {
            let row = KeysPlugin.search(query).remove(0);
            assert!(provider_is_current(query, &row, None, None));
            assert!(!provider_is_current(query, &row, Some(&HashSet::new()), None));
            let enabled = HashSet::from(["keys".to_owned()]);
            let caps = HashMap::from([("keys".to_owned(), Vec::new())]);
            assert!(!provider_is_current(query, &row, Some(&enabled), Some(&caps)));
        }
    }

    #[::core::prelude::v1::test]
    fn checked_dispatch_rejects_stale_forged_and_wrong_source_and_settles_failure_once() {
        let query = "keys text:你好";
        let invocation = invocation(KeysPlugin.search(query).remove(0));
        let calls = Cell::new(0);
        assert!(execute_checked(query, &invocation, None, None, preferences(), |spec, _| {
            assert_eq!(spec, "text:你好");
            calls.set(calls.get() + 1);
            Err(anyhow::anyhow!("handoff failed"))
        }).unwrap_err().to_string().contains("handoff failed"));
        assert_eq!(calls.get(), 1);
        let mut forged = invocation.clone();
        forged.original_action.label.push('!');
        assert!(execute_checked(query, &forged, None, None, preferences(), |_, _| panic!("forged")).is_err());
        assert!(execute_checked("keys Enter", &invocation, None, None, preferences(), |_, _| panic!("stale")).is_err());
        let mut wrong_source = invocation.clone();
        wrong_source.source = ActivationSource::Dashboard;
        assert!(execute_checked(query, &wrong_source, None, None, preferences(), |_, _| panic!("source")).is_err());
    }
}
