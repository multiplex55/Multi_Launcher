//! Window observation for explicit GPUI macro playback.
use multi_launcher::mkmacro::{
    DiagnosticKind, ExecResult, ExecutionDiagnostic, MkWindowMatcher, MkWindowMoveResizePayload,
    MkWindowPayload, MkWindowState, WindowBackend,
};
use std::sync::Arc;

pub(super) struct ReadOnlyWindows {
    backend: Arc<dyn WindowBackend>,
}

impl ReadOnlyWindows {
    pub(super) fn new(backend: Arc<dyn WindowBackend>) -> Self {
        Self { backend }
    }
}

fn mutation_unavailable() -> ExecResult {
    Err(ExecutionDiagnostic::new(
        DiagnosticKind::UnsupportedOperation,
        "Window changes are unavailable for GPUI macro playback.",
    ))
}

impl WindowBackend for ReadOnlyWindows {
    fn exists(&self, matcher: &MkWindowMatcher) -> ExecResult<bool> {
        self.backend.exists(matcher)
    }

    fn is_active(&self, matcher: &MkWindowMatcher) -> ExecResult<bool> {
        self.backend.is_active(matcher)
    }

    fn activate(&self, _: &MkWindowPayload) -> ExecResult {
        mutation_unavailable()
    }

    fn close(&self, _: &MkWindowMatcher) -> ExecResult {
        mutation_unavailable()
    }

    fn move_resize(&self, _: &MkWindowMoveResizePayload) -> ExecResult {
        mutation_unavailable()
    }

    fn set_state(&self, _: &MkWindowMatcher, _: MkWindowState) -> ExecResult {
        mutation_unavailable()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use multi_launcher::mkmacro::executor::fake::{FakeBackend, WindowCall};

    #[::core::prelude::v1::test]
    fn read_only_windows_delegates_observation_and_rejects_mutation() {
        let fake = Arc::new(FakeBackend::default());
        fake.conditions
            .lock()
            .unwrap()
            .insert("window_exists".into(), true);
        fake.conditions
            .lock()
            .unwrap()
            .insert("window_active".into(), true);
        let windows = ReadOnlyWindows::new(fake.clone());
        let matcher = MkWindowMatcher {
            title: Some("fixture".into()),
            ..Default::default()
        };
        assert!(windows.exists(&matcher).unwrap());
        assert!(windows.is_active(&matcher).unwrap());
        let activate = MkWindowPayload {
            matcher: matcher.clone(),
            wait: None,
        };
        let move_resize = MkWindowMoveResizePayload {
            matcher: matcher.clone(),
            x: Some(1),
            y: Some(2),
            width: None,
            height: None,
        };
        for result in [
            windows.activate(&activate),
            windows.close(&matcher),
            windows.move_resize(&move_resize),
            windows.set_state(&matcher, MkWindowState::Restore),
        ] {
            assert_eq!(
                result.unwrap_err().kind,
                DiagnosticKind::UnsupportedOperation
            );
        }
        assert_eq!(
            *fake.window_calls.lock().unwrap(),
            [
                WindowCall::Exists(matcher.clone()),
                WindowCall::IsActive(matcher),
            ]
        );
        assert!(fake.events().is_empty());
    }
}
