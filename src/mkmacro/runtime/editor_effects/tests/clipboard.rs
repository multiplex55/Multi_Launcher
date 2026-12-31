use super::*;
use crate::mkmacro::{
    MkCompareOp, MkFileCollisionPolicy, MkScreenshotDestination, MkScreenshotFormat,
    MkScreenshotPayload, MkValueSource, MkWriteClipboardTextPayload,
    executor::ClipboardBackend,
    runtime::InvocationSource,
};
use std::sync::Mutex;

#[derive(Debug, Clone, PartialEq, Eq)]
enum Operation {
    Read,
    Write(String),
}

struct ClipboardState {
    text: String,
    operations: Vec<Operation>,
    fail_read: bool,
}

struct MemoryClipboard(Mutex<ClipboardState>);

impl MemoryClipboard {
    fn new(text: &str, fail_read: bool) -> Self {
        Self(Mutex::new(ClipboardState { text: text.into(), operations: Vec::new(), fail_read }))
    }
}

impl ClipboardBackend for MemoryClipboard {
    fn snapshot_text(&self) -> ExecResult<String> {
        let mut state = self.0.lock().unwrap();
        state.operations.push(Operation::Read);
        if state.fail_read {
            return Err(ExecutionDiagnostic::new(DiagnosticKind::Backend, &state.text)
                .context("untrusted_detail", &state.text));
        }
        Ok(state.text.clone())
    }

    fn set_text(&self, text: &str) -> ExecResult {
        let mut state = self.0.lock().unwrap();
        state.text = text.into();
        state.operations.push(Operation::Write(text.into()));
        Ok(())
    }
}

fn read() -> MkAction {
    MkAction::ReadClipboardText { variable: "clipboard_text".into() }
}

fn write() -> MkAction {
    MkAction::WriteClipboardText(MkWriteClipboardTextPayload {
        source: MkValueSource::Variable { name: "clipboard_text".into() },
    })
}

#[test]
fn clipboard_profile_refuses_mixed_authority_and_hidden_effects() {
    let forbidden = [
        MkAction::Notify(Default::default()),
        MkAction::PlaySound(Default::default()),
        MkAction::OpenUrl(Default::default()),
        MkAction::Process(MkProcessPayload {
            program: "fixture.exe".into(), arguments: vec![], working_directory: None, wait: false,
        }),
        MkAction::WindowClose(Default::default()),
        MkAction::KeyPress(MkKey::Enter),
        MkAction::CallMacro(MkCallMacroPayload { macro_id: 2, ..Default::default() }),
        MkAction::PromptInput(Default::default()),
        MkAction::CaptureScreenshot(MkScreenshotPayload {
            region: Default::default(), destination: MkScreenshotDestination::Clipboard,
            path: None, format: MkScreenshotFormat::Png, collision: MkFileCollisionPolicy::Error,
            path_output: None,
        }),
        MkAction::If(MkCondition::All { conditions: vec![MkCondition::Not {
            condition: Box::new(MkCondition::WindowExists { matcher: Default::default() }),
        }] }),
    ];
    for action in forbidden {
        for enabled in [false, true] {
            let mut other = step(2, action.clone());
            other.enabled = enabled;
            let document = document(vec![step(1, read()), other]);
            assert!(PreparedExplicitRun::check_editor_clipboard_draft(&document, 1).is_err());
            assert!(PreparedExplicitRun::validate_editor_clipboard_draft(&document, 1).is_err());
        }
    }
    let mut disabled = step(1, read());
    disabled.enabled = false;
    let mut continuing = step(1, write());
    continuing.on_error = MkErrorPolicy::Continue;
    for steps in [vec![disabled], vec![continuing], vec![step(1, MkAction::Delay(Default::default()))]] {
        assert!(PreparedExplicitRun::check_editor_clipboard_draft(&document(steps), 1).is_err());
    }
    let malformed = document(vec![step(1, read()), step(2, MkAction::EndIf)]);
    assert!(PreparedExplicitRun::check_editor_clipboard_draft(&malformed, 1).is_ok());
    assert!(PreparedExplicitRun::validate_editor_clipboard_draft(&malformed, 1).is_err());
}

#[test]
fn clipboard_editor_run_is_scoped_and_redacts_debug_and_failures() {
    let secret = "private clipboard 雪\n${literal}";
    let condition = MkCondition::Variable {
        name: "clipboard_text".into(), op: MkCompareOp::NotEq, value: MkValue::String(String::new()),
    };
    let mut branch = step(2, MkAction::If(condition));
    branch.breakpoint = true;
    let document = document(vec![
        step(1, read()), branch, step(3, write()), step(4, MkAction::Else),
        step(5, MkAction::WriteClipboardText(MkWriteClipboardTextPayload {
            source: MkValueSource::Literal(MkValue::String("wrong branch".into())),
        })),
        step(6, MkAction::EndIf),
    ]);
    assert!(PreparedExplicitRun::validate_editor_clipboard_draft(&document, 1).is_ok());
    assert!(PreparedExplicitRun::required_kind(&document, 1).is_err());
    assert!(PreparedExplicitRun::required_debug_kind_for_subset(
        &document, 1, &MkInvocationSubset::Selected(vec![1]),
    ).is_err());
    let directory = tempfile::tempdir().unwrap();
    let (store, _) = MkMacroStore::open(directory.path()).unwrap();
    store.save(document).unwrap();
    let baseline = store.authoring_baseline().unwrap();
    let default_backend = Arc::new(FakeBackend::default());
    let runtime = Arc::new(MacroRuntime::new(Arc::new(store), default_backend.clone().backends()));
    let clipboard = Arc::new(MemoryClipboard::new(secret, false));
    let prepare = |debug, backend: Arc<MemoryClipboard>| {
        PreparedExplicitRun::compile_editor_clipboard_with_backend(
            &baseline, 1, debug, Default::default(), backend,
        ).unwrap()
    };
    assert!(runtime.start_explicit_with_source(
        prepare(false, clipboard.clone()), None, || true, InvocationSource::Hotkey,
    ).is_err());
    assert!(clipboard.0.lock().unwrap().operations.is_empty());
    let run = runtime.start_explicit(prepare(true, clipboard.clone()), None, || true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let snapshot = runtime.snapshot();
        if snapshot.run_id == run.id() && snapshot.state == RuntimeState::Paused {
            assert!(snapshot.debug_values_redacted);
            assert!(snapshot.debug_variables.is_empty());
            assert!(snapshot.debug_snapshot.as_ref().unwrap().variables.is_empty());
            assert!(!format!("{snapshot:?}").contains(secret));
            break;
        }
        assert!(Instant::now() < deadline, "debug did not pause: {snapshot:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(run.resume());
    assert_eq!(run.0.wait_completion(Duration::from_secs(10)).unwrap().state, RuntimeState::Completed);
    assert_eq!(clipboard.0.lock().unwrap().operations, [Operation::Read, Operation::Write(secret.into())]);
    assert!(!format!("{:?}", runtime.take_test_events()).contains(secret));
    assert!(default_backend.events().is_empty());

    let failing = Arc::new(MemoryClipboard::new(secret, true));
    let run = runtime.start_explicit(prepare(false, failing.clone()), None, || true).unwrap();
    assert_eq!(run.0.wait_completion(Duration::from_secs(10)).unwrap().state, RuntimeState::Failed);
    assert_eq!(failing.0.lock().unwrap().operations, [Operation::Read]);
    assert!(!format!("{:?}{:?}", runtime.snapshot(), runtime.take_test_events()).contains(secret));
    assert!(default_backend.events().is_empty());
}

#[test]
fn clipboard_editor_stop_before_dispatch_does_not_touch_clipboard() {
    let mut read_step = step(1, read());
    read_step.breakpoint = true;
    let directory = tempfile::tempdir().unwrap();
    let (store, _) = MkMacroStore::open(directory.path()).unwrap();
    store.save(document(vec![read_step, step(2, write())])).unwrap();
    let baseline = store.authoring_baseline().unwrap();
    let default_backend = Arc::new(FakeBackend::default());
    let runtime = Arc::new(MacroRuntime::new(Arc::new(store), default_backend.clone().backends()));
    let clipboard = Arc::new(MemoryClipboard::new("private", false));
    let prepared = PreparedExplicitRun::compile_editor_clipboard_with_backend(
        &baseline, 1, true, Default::default(), clipboard.clone(),
    ).unwrap();
    let run = runtime.start_explicit(prepared, None, || true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let snapshot = runtime.snapshot();
        if snapshot.run_id == run.id() && snapshot.state == RuntimeState::Paused { break; }
        assert!(Instant::now() < deadline, "debug did not pause: {snapshot:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(run.stop());
    assert_eq!(run.0.wait_completion(Duration::from_secs(10)).unwrap().state, RuntimeState::Stopped);
    assert!(clipboard.0.lock().unwrap().operations.is_empty());
    assert!(default_backend.events().is_empty());
}
