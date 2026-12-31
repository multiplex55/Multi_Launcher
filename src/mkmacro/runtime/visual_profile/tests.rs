use super::*;
use crate::mkmacro::MkMacroStore;
use crate::mkmacro::runtime::{ExplicitRunKind, MacroRuntime, PreparedExplicitRun, RuntimeState};
use crate::mkmacro::{
    MkCallMacroPayload, MkDelayPayload, MkImageNotFoundPolicy, MkImageOutputs, MkImagePayload,
    MkImageRef, MkImageSearchCondition, MkKey, MkMouseButton, MkPoint, MkValue, MkWaitOptions,
    MkWindowMatcher, MkWindowPayload,
    executor::fake::{FakeBackend, WindowCall},
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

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

fn macro_with(id: u64, steps: Vec<MkStep>) -> MkMacro {
    MkMacro {
        id,
        name: format!("Visual test {id}"),
        description: String::new(),
        enabled: true,
        hotkey: None,
        hotkey_scope: Default::default(),
        folder_id: None,
        playback: Default::default(),
        signature: Default::default(),
        steps,
    }
}

fn image_search() -> MkImageSearchCondition {
    MkImageSearchCondition {
        image: MkImageRef::from_filename("needle.png"),
        region: Default::default(),
        tolerance: 0,
        alpha: Default::default(),
        return_point: Default::default(),
    }
}

fn image_action() -> MkImagePayload {
    MkImagePayload {
        image: MkImageRef::from_filename("needle.png"),
        wait: MkWaitOptions {
            timeout_ms: 0,
            poll_interval_ms: 1,
        },
        region: Default::default(),
        tolerance: 0,
        alpha: Default::default(),
        return_point: Default::default(),
        not_found_policy: MkImageNotFoundPolicy::Fail,
        outputs: MkImageOutputs::default(),
    }
}

#[test]
fn visual_profile_rejects_effects_and_transitive_calls() {
    let root = macro_with(
        1,
        vec![step(
            1,
            MkAction::CallMacro(MkCallMacroPayload {
                macro_id: 2,
                ..Default::default()
            }),
        )],
    );
    let child = macro_with(2, vec![step(2, MkAction::ImageFind(image_action()))]);
    let mut document = MkMacroDocument {
        macros: vec![root, child],
        ..Default::default()
    };
    assert!(check(&document, 1, &MkInvocationSubset::Whole).is_ok());
    for action in [
        MkAction::ImageClick(image_action()),
        MkAction::KeyPress(MkKey::Enter),
        MkAction::MouseDown(MkMouseButton::Left),
        MkAction::WindowClose(MkWindowMatcher {
            title: Some("fixture".into()),
            ..Default::default()
        }),
        MkAction::ReadClipboardText {
            variable: "clipboard".into(),
        },
    ] {
        document.macros[1].steps[0].action = action;
        assert!(check(&document, 1, &MkInvocationSubset::Whole).is_err());
        document.macros[1].steps[0].enabled = false;
        assert!(check(&document, 1, &MkInvocationSubset::Whole).is_err());
        document.macros[1].steps[0].enabled = true;
    }
    document.macros[1].steps[0].action = MkAction::If(MkCondition::All {
        conditions: vec![MkCondition::Not {
            condition: Box::new(MkCondition::WindowExists {
                matcher: MkWindowMatcher {
                    title: Some("fixture".into()),
                    ..Default::default()
                },
            }),
        }],
    });
    assert!(check(&document, 1, &MkInvocationSubset::Whole).is_ok());
    document.macros[1].steps[0].action = MkAction::Delay(MkDelayPayload::default());
    document.macros[1].enabled = false;
    assert!(check(&document, 1, &MkInvocationSubset::Whole).is_err());
}

#[test]
fn visual_profile_rejects_malformed_flow_before_save() {
    let document = MkMacroDocument {
        macros: vec![macro_with(
            1,
            vec![
                step(1, MkAction::ImageFind(image_action())),
                step(2, MkAction::EndIf),
            ],
        )],
        ..Default::default()
    };
    assert!(
        PreparedExplicitRun::check_visual_draft(&document, 1, &MkInvocationSubset::Whole).is_ok()
    );
    assert!(
        PreparedExplicitRun::validate_visual_draft(&document, 1, &MkInvocationSubset::Whole)
            .is_err()
    );
}

#[test]
fn visual_profile_observes_windows_and_cancels_waits() {
    let matcher = MkWindowMatcher {
        title: Some("fixture".into()),
        ..Default::default()
    };
    let wait = || {
        MkAction::WindowWait(MkWindowPayload {
            matcher: matcher.clone(),
            wait: Some(MkWaitOptions {
                timeout_ms: 60_000,
                poll_interval_ms: 50,
            }),
        })
    };
    let mut breakpoint = step(
        6,
        MkAction::Delay(MkDelayPayload {
            fixed_ms: 0,
            ..Default::default()
        }),
    );
    breakpoint.breakpoint = true;
    let document = MkMacroDocument {
        macros: vec![
            macro_with(
                1,
                vec![
                    step(1, wait()),
                    step(
                        2,
                        MkAction::If(MkCondition::All {
                            conditions: vec![
                                MkCondition::WindowExists {
                                    matcher: matcher.clone(),
                                },
                                MkCondition::Any {
                                    conditions: vec![MkCondition::WindowActive {
                                        matcher: matcher.clone(),
                                    }],
                                },
                            ],
                        }),
                    ),
                    step(
                        3,
                        MkAction::SetVariable {
                            name: "observed".into(),
                            value: MkValue::Boolean(true),
                        },
                    ),
                    step(4, MkAction::EndIf),
                    breakpoint,
                ],
            ),
            macro_with(2, vec![step(10, wait())]),
        ],
        ..Default::default()
    };
    let directory = tempfile::tempdir().unwrap();
    let (store, _) = MkMacroStore::open(directory.path()).unwrap();
    store.save(document).unwrap();
    let baseline = store.authoring_baseline().unwrap();
    let fake = Arc::new(FakeBackend::default());
    fake.script_condition("window_exists", [false, true, true]);
    fake.conditions
        .lock()
        .unwrap()
        .insert("window_active".into(), true);
    let runtime = Arc::new(MacroRuntime::new(Arc::new(store), fake.clone().backends()));
    let prepare = |id, debug| {
        PreparedExplicitRun::compile_visual_with_arguments(
            &baseline,
            id,
            debug,
            &MkInvocationSubset::Whole,
            Default::default(),
        )
        .unwrap()
    };
    let run = runtime
        .start_explicit(prepare(1, true), None, || true)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let snapshot = runtime.snapshot();
        if snapshot.run_id == run.id() && snapshot.state == RuntimeState::Paused {
            assert_eq!(
                snapshot.debug_variables.get("observed"),
                Some(&MkValue::Boolean(true))
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "window observation did not pause: {snapshot:?}"
        );
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(run.resume());
    assert_eq!(
        run.0
            .wait_completion(Duration::from_secs(10))
            .unwrap()
            .state,
        RuntimeState::Completed
    );
    assert_eq!(
        *fake.window_calls.lock().unwrap(),
        [
            WindowCall::Exists(matcher.clone()),
            WindowCall::Exists(matcher.clone()),
            WindowCall::Exists(matcher.clone()),
            WindowCall::IsActive(matcher.clone()),
        ]
    );
    fake.window_calls.lock().unwrap().clear();
    let run = runtime
        .start_explicit(prepare(2, false), None, || true)
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while fake.window_calls.lock().unwrap().is_empty() {
        assert!(Instant::now() < deadline, "window wait did not start");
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
    assert!(
        fake.window_calls
            .lock()
            .unwrap()
            .iter()
            .all(|call| matches!(call, WindowCall::Exists(_)))
    );
    assert!(fake.events().is_empty());
}

#[test]
fn visual_profile_rejects_invalid_window_matchers_before_run() {
    let matcher = MkWindowMatcher {
        title_regex: Some("[".into()),
        ..Default::default()
    };
    for action in [
        MkAction::WindowWait(MkWindowPayload {
            matcher: matcher.clone(),
            wait: None,
        }),
        MkAction::If(MkCondition::Not {
            condition: Box::new(MkCondition::WindowActive {
                matcher: matcher.clone(),
            }),
        }),
    ] {
        let mut steps = vec![step(1, action.clone())];
        if matches!(action, MkAction::If(_)) {
            steps.push(step(2, MkAction::EndIf));
        }
        let document = MkMacroDocument {
            macros: vec![macro_with(1, steps)],
            ..Default::default()
        };
        assert!(
            PreparedExplicitRun::validate_visual_draft(&document, 1, &MkInvocationSubset::Whole)
                .is_err()
        );
    }
}

#[test]
fn visual_profile_runs_and_debugs_scripted_search() {
    let mut breakpoint = step(7, MkAction::Delay(MkDelayPayload::default()));
    breakpoint.breakpoint = true;
    let root = macro_with(
        1,
        vec![
            step(
                1,
                MkAction::If(MkCondition::ImageSearch {
                    search: image_search(),
                    found: true,
                }),
            ),
            step(
                2,
                MkAction::SetVariable {
                    name: "matched".into(),
                    value: MkValue::Boolean(true),
                },
            ),
            step(3, MkAction::Else),
            step(
                4,
                MkAction::SetVariable {
                    name: "matched".into(),
                    value: MkValue::Boolean(false),
                },
            ),
            step(5, MkAction::EndIf),
            step(
                6,
                MkAction::CallMacro(MkCallMacroPayload {
                    macro_id: 2,
                    ..Default::default()
                }),
            ),
            breakpoint,
        ],
    );
    let document = MkMacroDocument {
        macros: vec![
            root,
            macro_with(2, vec![step(8, MkAction::Delay(MkDelayPayload::default()))]),
        ],
        ..Default::default()
    };
    let directory = tempfile::tempdir().unwrap();
    let (store, _) = MkMacroStore::open(directory.path()).unwrap();
    store.save(document).unwrap();
    let baseline = store.authoring_baseline().unwrap();
    assert!(PreparedExplicitRun::compile(&baseline, 1).is_err());
    let fake = Arc::new(FakeBackend::default());
    for _ in 0..2 {
        fake.script_image(
            MkImageRef::from_filename("needle.png"),
            Ok(Some(MkPoint { x: 10, y: 20 })),
        );
    }
    let runtime = Arc::new(MacroRuntime::new(Arc::new(store), fake.clone().backends()));
    for debug in [false, true] {
        let prepared = PreparedExplicitRun::compile_visual_with_arguments(
            &baseline,
            1,
            debug,
            &MkInvocationSubset::Whole,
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
                    assert_eq!(
                        snapshot.debug_variables.get("matched"),
                        Some(&MkValue::Boolean(true))
                    );
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "debug run did not pause: {snapshot:?}"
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
    assert!(
        fake.image_results
            .lock()
            .unwrap()
            .values()
            .all(|queue| queue.is_empty())
    );
    assert!(fake.events().is_empty());
}
