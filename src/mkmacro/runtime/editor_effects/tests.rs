use super::*;
use crate::mkmacro::{
    MkCallMacroPayload, MkCondition, MkDelayPayload, MkErrorPolicy, MkInvocationSubset, MkKey, MkMacroStore,
    MkNotifyPayload, MkOpenFolderPayload, MkOpenUrlPayload, MkPlaySoundPayload, MkProcessPayload,
    MkStep, MkValue, MkWindowMoveResizePayload, MkWindowPayload, MkWindowState,
    executor::fake::{FakeBackend, WindowCall},
    runtime::{ExplicitRunKind, MacroRuntime, PreparedExplicitRun, RuntimeState},
};
use std::{
    path::PathBuf,
    sync::Arc,
    time::{Duration, Instant},
};

mod clipboard;

fn step(id: u64, action: MkAction) -> MkStep {
    MkStep {
        id,
        enabled: true,
        breakpoint: false,
        repeat: 1,
        delay_after_ms: 0,
        on_error: Default::default(),
        metadata: Default::default(),
        action,
    }
}

fn document(steps: Vec<MkStep>) -> MkMacroDocument {
    MkMacroDocument {
        macros: vec![MkMacro {
            id: 1,
            name: "Editor effects fixture".into(),
            description: String::new(),
            enabled: true,
            hotkey: None,
            hotkey_scope: Default::default(),
            folder_id: None,
            playback: Default::default(),
            signature: Default::default(),
            steps,
        }],
        ..Default::default()
    }
}

fn executable_fixture(directory: &Path) -> PathBuf {
    let path = directory.join("fixture.exe");
    #[cfg(windows)]
    {
        let source = PathBuf::from(std::env::var_os("SystemRoot").unwrap())
            .join("System32")
            .join("where.exe");
        std::fs::copy(source, &path).unwrap();
    }
    #[cfg(not(windows))]
    {
        let mut image = vec![0u8; 90];
        image[..2].copy_from_slice(b"MZ");
        image[0x3c..0x40].copy_from_slice(&64u32.to_le_bytes());
        image[64..68].copy_from_slice(b"PE\0\0");
        image[84..86].copy_from_slice(&2u16.to_le_bytes());
        image[86..88].copy_from_slice(&2u16.to_le_bytes());
        image[88..90].copy_from_slice(&0x010bu16.to_le_bytes());
        std::fs::write(&path, image).unwrap();
    }
    path
}

fn process(path: &Path, wait: bool) -> MkAction {
    MkAction::Process(MkProcessPayload {
        program: path.to_str().unwrap().into(),
        arguments: vec!["${value}".into()],
        working_directory: None,
        wait,
    })
}

fn window_matcher() -> MkWindowMatcher {
    MkWindowMatcher {
        process: Some("fixture.exe".into()),
        title: Some("Fixture".into()),
        ..Default::default()
    }
}

fn window_actions(matcher: &MkWindowMatcher) -> Vec<MkAction> {
    vec![
        MkAction::WindowActivate(MkWindowPayload { matcher: matcher.clone(), wait: None }),
        MkAction::WindowClose(matcher.clone()),
        MkAction::WindowMoveResize(MkWindowMoveResizePayload {
            matcher: matcher.clone(), x: Some(1), y: Some(2), width: Some(300), height: Some(200),
        }),
        MkAction::WindowState { matcher: matcher.clone(), state: MkWindowState::Restore },
    ]
}

#[test]
fn editor_windows_require_specific_targets_enabled_steps_and_stop_on_error() {
    let matcher = window_matcher();
    assert!(PreparedExplicitRun::check_editor_window_matcher(&matcher).is_ok());
    let regex = MkWindowMatcher {
        title: None, title_regex: Some("(?i)^Fixture.*$".into()), ..matcher.clone()
    };
    assert!(PreparedExplicitRun::check_editor_window_matcher(&regex).is_ok());
    for invalid in [
        MkWindowMatcher::default(),
        MkWindowMatcher { process: None, ..matcher.clone() },
        MkWindowMatcher { process: Some("*.exe".into()), ..matcher.clone() },
        MkWindowMatcher { process: Some("${process}.exe".into()), ..matcher.clone() },
        MkWindowMatcher { title: Some("  ".into()), ..matcher.clone() },
        MkWindowMatcher { class: Some(String::new()), ..matcher.clone() },
        MkWindowMatcher { title_regex: Some("^Fixture".into()), ..matcher.clone() },
        MkWindowMatcher { title: None, title_regex: Some(".*".into()), ..matcher.clone() },
        MkWindowMatcher { title: None, title_regex: Some("^.*$".into()), ..matcher.clone() },
        MkWindowMatcher { title: None, title_regex: Some("^Fixture|.*".into()), ..matcher.clone() },
        MkWindowMatcher { title: None, title_regex: Some("^Fixture[".into()), ..matcher.clone() },
    ] {
        assert!(PreparedExplicitRun::check_editor_window_matcher(&invalid).is_err(), "{invalid:?}");
    }
    for action in window_actions(&matcher) {
        let valid = step(1, action.clone());
        assert!(check(&document(vec![valid.clone()]), 1).is_ok());
        let mut disabled = valid.clone();
        disabled.enabled = false;
        assert!(check(&document(vec![disabled]), 1).is_err());
        let mut continuing = valid;
        continuing.on_error = MkErrorPolicy::Continue;
        assert!(check(&document(vec![continuing]), 1).is_err());
        let document = document(vec![step(1, action)]);
        assert!(PreparedExplicitRun::required_kind(&document, 1).is_err());
        assert!(PreparedExplicitRun::required_debug_kind_for_subset(
            &document, 1, &MkInvocationSubset::Selected(vec![1]),
        ).is_err());
    }
}

#[test]
fn editor_window_authority_is_per_run_and_stops_on_failure() {
    let directory = tempfile::tempdir().unwrap();
    let matcher = window_matcher();
    let actions = window_actions(&matcher);
    let document = document(actions.iter().cloned().enumerate()
        .map(|(index, action)| {
            let mut step = step(index as u64 + 1, action);
            step.breakpoint = index == 0;
            step
        }).collect());
    let (store, _) = MkMacroStore::open(directory.path()).unwrap();
    store.save(document).unwrap();
    let baseline = store.authoring_baseline().unwrap();
    let default_backend = Arc::new(FakeBackend::default());
    let runtime = Arc::new(MacroRuntime::new(Arc::new(store), default_backend.clone().backends()));
    assert!(PreparedExplicitRun::compile_editor_effects_with_arguments(
        &baseline, 1, false, Default::default(),
    ).is_err());

    let first = Arc::new(FakeBackend::default());
    let prepare = |backend: Arc<FakeBackend>| PreparedExplicitRun::compile_editor_effects_with_windows(
        &baseline, 1, false, Default::default(), backend,
    ).unwrap();
    let run = runtime.start_explicit(prepare(first.clone()), None, || true).unwrap();
    assert_eq!(run.0.wait_completion(Duration::from_secs(10)).unwrap().state, RuntimeState::Completed);
    let expected = [
        WindowCall::Activate(MkWindowPayload { matcher: matcher.clone(), wait: None }),
        WindowCall::Close(matcher.clone()),
        match &actions[2] { MkAction::WindowMoveResize(payload) => WindowCall::MoveResize(payload.clone()), _ => unreachable!() },
        WindowCall::SetState(matcher, MkWindowState::Restore),
    ];
    assert_eq!(*first.window_calls.lock().unwrap(), expected);
    assert!(default_backend.window_calls.lock().unwrap().is_empty());

    let second = Arc::new(FakeBackend::default());
    second.fail("window_close", ExecutionDiagnostic::new(DiagnosticKind::Backend, "fixture failure"));
    let run = runtime.start_explicit(prepare(second.clone()), None, || true).unwrap();
    assert_eq!(run.0.wait_completion(Duration::from_secs(10)).unwrap().state, RuntimeState::Failed);
    assert_eq!(*second.window_calls.lock().unwrap(), expected[..2]);
    assert_eq!(*first.window_calls.lock().unwrap(), expected);
    assert!(default_backend.window_calls.lock().unwrap().is_empty());

    let stopped = Arc::new(FakeBackend::default());
    let prepared = PreparedExplicitRun::compile_editor_effects_with_windows(
        &baseline, 1, true, Default::default(), stopped.clone(),
    ).unwrap();
    let run = runtime.start_explicit(prepared, None, || true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let snapshot = runtime.snapshot();
        if snapshot.run_id == run.id() && snapshot.state == RuntimeState::Paused {
            break;
        }
        assert!(Instant::now() < deadline, "debug did not pause: {snapshot:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(run.stop());
    assert_eq!(run.0.wait_completion(Duration::from_secs(10)).unwrap().state, RuntimeState::Stopped);
    assert!(stopped.window_calls.lock().unwrap().is_empty());
    assert!(default_backend.window_calls.lock().unwrap().is_empty());
}

#[test]
fn editor_effects_reject_ambiguous_windows_paths() {
    for path in [
        r"C:\Program Files\Example\app.exe",
        r"d:\工具\app.exe",
    ] {
        assert!(windows_path_is_unambiguous(path), "{path}");
    }
    for path in [
        r"app.exe", r"C:app.exe", r"C:/app.exe", r"\\server\share\app.exe",
        r"\\?\C:\app.exe", r"C:\folder\..\app.exe", r"C:\folder\.\app.exe",
        r"C:\folder\\app.exe", r"C:\folder\app.exe:stream", r"C:\PROGRA~1\app.exe",
        r"C:\folder.\app.exe", r"C:\folder \app.exe", r"C:\NUL.exe",
        r"C:\COM1\app.exe", r"C:\LPT¹.exe",
    ] {
        assert!(!windows_path_is_unambiguous(path), "{path}");
    }
}

#[cfg(windows)]
#[test]
fn editor_effects_pin_executable_and_ancestors_until_the_worker_finishes() {
    use std::fs::{self, OpenOptions};

    let directory = tempfile::tempdir().unwrap();
    let bin = directory.path().join("bin");
    fs::create_dir(&bin).unwrap();
    let executable = executable_fixture(&bin);
    let replacement = directory.path().join("replacement.exe");
    fs::copy(&executable, &replacement).unwrap();
    let moved = directory.path().join("moved");
    let mut pause = step(1, MkAction::Delay(MkDelayPayload::default()));
    pause.breakpoint = true;
    let document = document(vec![pause, step(2, process(&executable, false))]);
    let (store, _) = MkMacroStore::open(directory.path()).unwrap();
    store.save(document).unwrap();
    let baseline = store.authoring_baseline().unwrap();
    let fake = Arc::new(FakeBackend::default());
    let runtime = Arc::new(MacroRuntime::new(Arc::new(store), fake.clone().backends()));
    let prepare = || PreparedExplicitRun::compile_editor_effects_with_arguments(
        &baseline, 1, true, Default::default(),
    ).unwrap();
    let assert_pinned = || {
        assert!(OpenOptions::new().write(true).open(&executable).is_err());
        assert!(fs::rename(&replacement, &executable).is_err());
        assert!(fs::remove_file(&executable).is_err());
        assert!(fs::rename(&bin, &moved).is_err());
    };

    let prepared = prepare();
    assert_pinned();
    drop(prepared);
    assert!(OpenOptions::new().write(true).open(&executable).is_ok());

    let run = runtime.start_explicit(prepare(), None, || true).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let snapshot = runtime.snapshot();
        if snapshot.run_id == run.id() && snapshot.state == RuntimeState::Paused {
            break;
        }
        assert!(Instant::now() < deadline, "debug did not pause: {snapshot:?}");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_pinned();
    assert!(run.stop());
    assert_eq!(run.0.wait_completion(Duration::from_secs(10)).unwrap().state, RuntimeState::Stopped);
    assert!(fake.processes.lock().unwrap().is_empty());
    // Completion releases the worker's handles even while the UI run is retained.
    fs::rename(&replacement, &executable).unwrap();
    fs::rename(&bin, &moved).unwrap();
}

#[test]
fn editor_effects_runs_and_debugs_only_through_fake_backends() {
    let directory = tempfile::tempdir().unwrap();
    let executable = executable_fixture(directory.path());
    let mut breakpoint = step(
        7,
        MkAction::Delay(MkDelayPayload {
            fixed_ms: 0,
            ..Default::default()
        }),
    );
    breakpoint.breakpoint = true;
    let document = document(vec![
        step(
            1,
            MkAction::SetVariable {
                name: "value".into(),
                value: MkValue::String("argument".into()),
            },
        ),
        step(
            2,
            MkAction::Notify(MkNotifyPayload {
                title: "Fixture".into(),
                ..Default::default()
            }),
        ),
        step(
            3,
            MkAction::PlaySound(MkPlaySoundPayload {
                sound: "Alarm.wav".into(),
            }),
        ),
        step(
            4,
            MkAction::OpenFolder(MkOpenFolderPayload {
                path: directory.path().to_str().unwrap().into(),
            }),
        ),
        step(
            5,
            MkAction::OpenUrl(MkOpenUrlPayload {
                url: "https://example.test/fixture".into(),
            }),
        ),
        step(6, process(&executable, false)),
        breakpoint,
    ]);
    assert!(PreparedExplicitRun::required_kind(&document, 1).is_err());
    assert!(PreparedExplicitRun::required_debug_kind(&document, 1).is_err());
    let (store, _) = MkMacroStore::open(directory.path()).unwrap();
    store.save(document).unwrap();
    let baseline = store.authoring_baseline().unwrap();
    let fake = Arc::new(FakeBackend::default());
    let runtime = Arc::new(MacroRuntime::new(Arc::new(store), fake.clone().backends()));
    for debug in [false, true] {
        let prepared = PreparedExplicitRun::compile_editor_effects_with_arguments(
            &baseline,
            1,
            debug,
            Default::default(),
        )
        .unwrap();
        assert_eq!(prepared.kind(), ExplicitRunKind::NoInput);
        let run = runtime.start_explicit(prepared, None, || true).unwrap();
        if debug {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let snapshot = runtime.snapshot();
                if snapshot.run_id == run.id() && snapshot.state == RuntimeState::Paused {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "debug did not pause: {snapshot:?}"
                );
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(run.resume());
        }
        assert_eq!(
            run.0
                .wait_completion(Duration::from_secs(10))
                .unwrap()
                .state,
            RuntimeState::Completed
        );
    }
    assert_eq!(fake.notifications.lock().unwrap().len(), 2);
    assert_eq!(fake.sounds(), ["Alarm.wav", "Alarm.wav"]);
    assert_eq!(fake.opened_folders.lock().unwrap().len(), 2);
    assert_eq!(
        *fake.opened_urls.lock().unwrap(),
        [
            "https://example.test/fixture",
            "https://example.test/fixture"
        ]
    );
    let processes = fake.processes.lock().unwrap();
    assert_eq!(processes.len(), 2);
    assert!(
        processes
            .iter()
            .all(|process| !process.wait && process.arguments == ["argument"])
    );
}

#[test]
fn editor_effects_reject_hidden_structured_and_disabled_effects() {
    let notify = || MkAction::Notify(MkNotifyPayload::default());
    let mut disabled = step(1, notify());
    disabled.enabled = false;
    for steps in [
        vec![disabled, step(2, MkAction::Delay(Default::default()))],
        vec![
            step(1, notify()),
            step(
                2,
                MkAction::CallMacro(MkCallMacroPayload {
                    macro_id: 2,
                    ..Default::default()
                }),
            ),
        ],
        vec![
            step(1, MkAction::If(MkCondition::All { conditions: vec![] })),
            step(2, notify()),
            step(3, MkAction::EndIf),
        ],
        vec![step(1, notify()), step(2, MkAction::KeyPress(MkKey::Enter))],
        vec![
            step(1, notify()),
            step(2, MkAction::Return(Default::default())),
        ],
    ] {
        assert!(check(&document(steps), 1).is_err());
    }
    assert!(
        check(
            &document(vec![step(1, MkAction::Delay(Default::default()))]),
            1
        )
        .is_err()
    );
}

#[test]
fn editor_effects_validate_process_files_and_canonical_payloads() {
    let directory = tempfile::tempdir().unwrap();
    let executable = executable_fixture(directory.path());
    assert!(validate_process_file(executable.to_str().unwrap()).is_ok());
    for path in [
        "relative.exe",
        "${program}.exe",
        "",
        "program.bat",
        "program.cmd",
        "program.ps1",
    ] {
        assert!(validate_process_file(path).is_err());
    }
    let text = directory.path().join("text.exe");
    std::fs::write(&text, b"not an executable").unwrap();
    let shell = directory.path().join("cmd.exe");
    std::fs::copy(&executable, &shell).unwrap();
    let missing = directory.path().join("missing.exe");
    for path in [&text, &shell, &missing] {
        let document = document(vec![step(1, process(path, false))]);
        assert!(PreparedExplicitRun::validate_editor_effects_draft(&document, 1).is_err());
    }
    assert!(check(&document(vec![step(1, process(&executable, true))]), 1).is_err());
    for action in [
        MkAction::Notify(MkNotifyPayload {
            title: "".into(),
            ..Default::default()
        }),
        MkAction::PlaySound(MkPlaySoundPayload {
            sound: "missing.wav".into(),
        }),
        MkAction::OpenFolder(MkOpenFolderPayload { path: "".into() }),
        MkAction::OpenUrl(MkOpenUrlPayload {
            url: "file:///tmp/test".into(),
        }),
    ] {
        assert!(
            PreparedExplicitRun::validate_editor_effects_draft(&document(vec![step(1, action)]), 1)
                .is_err()
        );
    }
}

#[test]
fn editor_effects_stop_before_dispatch_and_halt_after_backend_failure() {
    let directory = tempfile::tempdir().unwrap();
    let mut url = step(
        1,
        MkAction::OpenUrl(MkOpenUrlPayload {
            url: "https://example.test/fixture".into(),
        }),
    );
    url.breakpoint = true;
    let document = document(vec![
        url,
        step(2, MkAction::Notify(MkNotifyPayload::default())),
    ]);
    let (store, _) = MkMacroStore::open(directory.path()).unwrap();
    store.save(document).unwrap();
    let baseline = store.authoring_baseline().unwrap();
    let fake = Arc::new(FakeBackend::default());
    let runtime = Arc::new(MacroRuntime::new(Arc::new(store), fake.clone().backends()));
    let prepare = |debug| {
        PreparedExplicitRun::compile_editor_effects_with_arguments(
            &baseline,
            1,
            debug,
            Default::default(),
        )
        .unwrap()
    };
    let run = runtime
        .start_explicit(prepare(true), None, || true)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let snapshot = runtime.snapshot();
        if snapshot.run_id == run.id() && snapshot.state == RuntimeState::Paused {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "debug did not pause: {snapshot:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(run.stop());
    assert_eq!(
        run.0
            .wait_completion(Duration::from_secs(10))
            .unwrap()
            .state,
        RuntimeState::Stopped
    );
    assert_eq!(*fake.open_url_attempts.lock().unwrap(), 0);
    assert!(fake.notifications.lock().unwrap().is_empty());
    fake.fail(
        "open_url",
        ExecutionDiagnostic::new(DiagnosticKind::Backend, "fixture failure"),
    );
    let run = runtime
        .start_explicit(prepare(false), None, || true)
        .unwrap();
    assert_eq!(
        run.0
            .wait_completion(Duration::from_secs(10))
            .unwrap()
            .state,
        RuntimeState::Failed
    );
    assert_eq!(*fake.open_url_attempts.lock().unwrap(), 1);
    assert!(fake.notifications.lock().unwrap().is_empty());
}
