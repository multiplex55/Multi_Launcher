//! Window observation for explicit GPUI macro playback.
use multi_launcher::mkmacro::{
    DiagnosticKind, ExecResult, ExecutionDiagnostic, MkWindowMatcher, MkWindowMoveResizePayload,
    MkWindowPayload, MkWindowState, WindowBackend, runtime::PreparedExplicitRun,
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

/// Installed only for an explicitly admitted editor-effects run.
pub(super) struct EditorWindows {
    backend: Arc<dyn WindowBackend>,
    own_executable: Option<String>,
}

fn executable_basename(value: &str) -> &str {
    value.rsplit(['/', '\\']).next().unwrap_or(value)
}

fn specific_window_matcher(matcher: &MkWindowMatcher, own_executable: Option<&str>) -> bool {
    let Some(own_executable) = own_executable.filter(|name| !name.is_empty()) else { return false; };
    if PreparedExplicitRun::check_editor_window_matcher(matcher).is_err() { return false; }
    let Some(process) = matcher.process.as_deref() else { return false; };
    let process_name = executable_basename(process);
    !process_name.is_empty() && !process_name.eq_ignore_ascii_case(executable_basename(own_executable))
}

impl EditorWindows {
    pub(super) fn new(backend: Arc<dyn WindowBackend>) -> Self {
        let own_executable = std::env::current_exe().ok()
            .and_then(|path| path.file_name().map(|name| name.to_string_lossy().into_owned()));
        Self { backend, own_executable }
    }

    fn check(&self, matcher: &MkWindowMatcher) -> ExecResult {
        if specific_window_matcher(matcher, self.own_executable.as_deref()) {
            Ok(())
        } else {
            Err(ExecutionDiagnostic::new(
                DiagnosticKind::InvalidTarget,
                "Window changes require a named external process and a specific title or title regex.",
            ))
        }
    }
}

impl WindowBackend for EditorWindows {
    fn exists(&self, matcher: &MkWindowMatcher) -> ExecResult<bool> {
        self.backend.exists(matcher)
    }

    fn is_active(&self, matcher: &MkWindowMatcher) -> ExecResult<bool> {
        self.backend.is_active(matcher)
    }

    fn activate(&self, payload: &MkWindowPayload) -> ExecResult {
        self.check(&payload.matcher)?;
        self.backend.activate(payload)
    }

    fn close(&self, matcher: &MkWindowMatcher) -> ExecResult {
        self.check(matcher)?;
        self.backend.close(matcher)
    }

    fn move_resize(&self, payload: &MkWindowMoveResizePayload) -> ExecResult {
        self.check(&payload.matcher)?;
        self.backend.move_resize(payload)
    }

    fn set_state(&self, matcher: &MkWindowMatcher, state: MkWindowState) -> ExecResult {
        self.check(matcher)?;
        self.backend.set_state(matcher, state)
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
    fn editor_windows_requires_specific_external_matchers() {
        let mut matcher = MkWindowMatcher::default();
        assert!(!specific_window_matcher(&matcher, Some("launcher.exe")));
        matcher.process = Some("fixture.exe".into());
        assert!(!specific_window_matcher(&matcher, Some("launcher.exe")));
        matcher.title = Some("Fixture document".into());
        assert!(specific_window_matcher(&matcher, Some("launcher.exe")));
        assert!(!specific_window_matcher(&matcher, None));
        matcher.process = Some(r"C:\\Apps\\LAUNCHER.EXE".into());
        assert!(!specific_window_matcher(&matcher, Some("launcher.exe")));
        matcher.process = Some("fixture.exe".into());
        matcher.title = None;
        matcher.title_regex = Some(".*".into());
        assert!(!specific_window_matcher(&matcher, Some("launcher.exe")));
        matcher.title_regex = Some("[".into());
        assert!(!specific_window_matcher(&matcher, Some("launcher.exe")));
        matcher.title_regex = Some("^Fixture [0-9]+$".into());
        assert!(specific_window_matcher(&matcher, Some("launcher.exe")));
    }

    #[::core::prelude::v1::test]
    fn editor_windows_delegates_only_guarded_mutations() {
        let fake = Arc::new(FakeBackend::default());
        let windows = EditorWindows { backend: fake.clone(), own_executable: Some("launcher.exe".into()) };
        let rejected = MkWindowMatcher { process: Some("launcher.exe".into()),
            title: Some("Launcher".into()), ..Default::default() };
        let allowed = MkWindowMatcher { process: Some("fixture.exe".into()),
            title: Some("Fixture".into()), ..Default::default() };
        let activate = MkWindowPayload { matcher: rejected.clone(), wait: None };
        let movement = MkWindowMoveResizePayload { matcher: rejected.clone(),
            x: Some(1), y: Some(2), width: None, height: None };
        for result in [windows.activate(&activate), windows.close(&rejected),
            windows.move_resize(&movement), windows.set_state(&rejected, MkWindowState::Restore)] {
            assert_eq!(result.unwrap_err().kind, DiagnosticKind::InvalidTarget);
        }
        assert!(fake.window_calls.lock().unwrap().is_empty());
        let activate = MkWindowPayload { matcher: allowed.clone(), wait: None };
        let movement = MkWindowMoveResizePayload { matcher: allowed.clone(),
            x: Some(1), y: Some(2), width: None, height: None };
        windows.activate(&activate).unwrap();
        windows.close(&allowed).unwrap();
        windows.move_resize(&movement).unwrap();
        windows.set_state(&allowed, MkWindowState::Restore).unwrap();
        assert_eq!(*fake.window_calls.lock().unwrap(), [
            WindowCall::Activate(activate), WindowCall::Close(allowed.clone()),
            WindowCall::MoveResize(movement), WindowCall::SetState(allowed, MkWindowState::Restore),
        ]);
    }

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
