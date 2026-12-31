use super::*;
use crate::mkmacro::MkMacroStore;
use crate::mkmacro::runtime::{ExplicitRunKind, MacroRuntime, PreparedExplicitRun, RuntimeState};
use crate::mkmacro::{
    MkCallMacroPayload, MkDelayPayload, MkImageNotFoundPolicy, MkImageOutputs, MkImagePayload,
    MkImageRef, MkImageSearchCondition, MkKey, MkMouseButton, MkPoint, MkValue, MkWaitOptions,
    MkWindowMatcher, executor::fake::FakeBackend,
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
                matcher: MkWindowMatcher::default(),
            }),
        }],
    });
    assert!(check(&document, 1, &MkInvocationSubset::Whole).is_err());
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
