use multi_launcher::mkmacro::{
    direct_open::{OpenFolderTarget, OpenUrlTarget},
    ExecResult, LauncherBackend, LauncherCommandBroker, MkProcessPayload, RunControl,
};
use std::sync::Arc;

/// Keep the existing effect backend while admitting queries through the
/// frontend-owned checked consumer.
pub(super) struct CheckedLauncher {
    effects: Arc<dyn LauncherBackend>,
    queries: Arc<dyn LauncherBackend>,
}

impl CheckedLauncher {
    pub(super) fn new(effects: Arc<dyn LauncherBackend>, queries: Arc<LauncherCommandBroker>) -> Self {
        Self { effects, queries }
    }
}

impl LauncherBackend for CheckedLauncher {
    fn supports_checked_queries(&self) -> bool {
        self.queries.supports_checked_queries()
    }

    fn launch_process(&self, payload: &MkProcessPayload) -> ExecResult {
        self.effects.launch_process(payload)
    }

    fn command(&self, query: &str, control: &RunControl) -> ExecResult {
        self.queries.command(query, control)
    }

    fn resolved_legacy(&self, action: &multi_launcher::actions::Action, control: &RunControl) -> ExecResult {
        self.effects.resolved_legacy(action, control)
    }

    fn open_folder(&self, target: &OpenFolderTarget, control: &RunControl) -> ExecResult {
        self.effects.open_folder(target, control)
    }

    fn open_url(&self, target: &OpenUrlTarget, control: &RunControl) -> ExecResult {
        self.effects.open_url(target, control)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[derive(Default)]
    struct Fake {
        processes: AtomicUsize,
        commands: AtomicUsize,
        checked: bool,
    }

    impl LauncherBackend for Fake {
        fn supports_checked_queries(&self) -> bool { self.checked }
        fn launch_process(&self, _: &MkProcessPayload) -> ExecResult {
            self.processes.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn command(&self, _: &str, _: &RunControl) -> ExecResult {
            self.commands.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn resolved_legacy(&self, _: &multi_launcher::actions::Action, _: &RunControl) -> ExecResult { Ok(()) }
        fn open_folder(&self, _: &OpenFolderTarget, _: &RunControl) -> ExecResult { Ok(()) }
        fn open_url(&self, _: &OpenUrlTarget, _: &RunControl) -> ExecResult { Ok(()) }
    }

    #[::core::prelude::v1::test]
    fn checked_queries_preserve_existing_process_route() {
        let effects = Arc::new(Fake::default());
        let queries = Arc::new(Fake { checked: true, ..Default::default() });
        let launcher = CheckedLauncher { effects: effects.clone(), queries: queries.clone() };
        assert!(launcher.supports_checked_queries());
        let process = MkProcessPayload {
            program: "synthetic".into(), arguments: vec![], working_directory: None, wait: false,
        };
        let control = RunControl::default();
        launcher.launch_process(&process).unwrap();
        launcher.command("hash", &control).unwrap();
        assert_eq!(effects.processes.load(Ordering::SeqCst), 1);
        assert_eq!(effects.commands.load(Ordering::SeqCst), 0);
        assert_eq!(queries.processes.load(Ordering::SeqCst), 0);
        assert_eq!(queries.commands.load(Ordering::SeqCst), 1);
    }
}
