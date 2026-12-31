use super::*;
use crate::mkmacro::MkMacroStore;
use crate::mkmacro::runtime::{ExplicitRunKind, MacroRuntime, PreparedExplicitRun, RuntimeState};
use crate::mkmacro::{
    CapturedRegion, DiagnosticKind, ExecResult, ExecutionDiagnostic, ImageImportChoice,
    MkCallMacroPayload, MkCompareOp, MkCoordinateTarget, MkDelayPayload, MkImageNotFoundPolicy, MkImageOutputs,
    MkImagePayload, MkImageRef, MkImageSearchCondition, MkKey, MkMouseButton, MkPixelSearchPayload,
    MkPoint, MkValue, MkWaitOptions, MkWindowMatcher, MkWindowPayload, ProductionVisualSearch,
    ScreenCaptureBackend, ScreenRect, SearchRegion, WindowsScreenBackend, cancelled_error,
    executor::fake::{FakeBackend, WindowCall},
    screen::{WindowsGeometry, image_found_variable, image_result_variable, pixel_found_variable, pixel_result_variable},
    windows::WindowCandidate,
};
use image::{Rgba, RgbaImage};
use std::{
    sync::{Arc, Mutex},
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

/// The same geometry and visual resolver used by playback, backed only by pixels
/// in memory. No platform window or screen APIs are reachable from this fixture.
struct FixtureGeometry {
    rect: ScreenRect,
}

impl WindowsGeometry for FixtureGeometry {
    fn virtual_desktop(&self) -> ExecResult<(i32, i32, i32, i32)> {
        Ok((self.rect.x, self.rect.y, self.rect.width as i32, self.rect.height as i32))
    }
    fn foreground_window(&self) -> ExecResult<Option<isize>> { Ok(None) }
    fn client_origin(&self, _: isize) -> ExecResult<MkPoint> {
        Err(ExecutionDiagnostic::new(DiagnosticKind::UnsupportedOperation, "no fixture windows"))
    }
    fn top_level_windows(&self) -> ExecResult<Vec<WindowCandidate>> { Ok(Vec::new()) }
}

struct FixtureCapture {
    frame: CapturedRegion,
    calls: Mutex<Vec<ScreenRect>>,
}

impl ScreenCaptureBackend for FixtureCapture {
    fn virtual_desktop(&self) -> ExecResult<ScreenRect> { Ok(self.frame.rect()) }
    fn region_bounds(&self, region: &SearchRegion) -> ExecResult<ScreenRect> {
        match region {
            SearchRegion::Desktop => Ok(self.frame.rect()),
            SearchRegion::Rectangle { rect } => Ok(*rect),
            _ => Err(ExecutionDiagnostic::new(DiagnosticKind::UnsupportedOperation, "no fixture windows")),
        }
    }
    fn capture_rect(&self, rect: ScreenRect, cancelled: &dyn Fn() -> bool) -> ExecResult<RgbaImage> {
        if cancelled() { return Err(cancelled_error()); }
        if !self.frame.rect().contains(rect) {
            return Err(ExecutionDiagnostic::new(DiagnosticKind::InvalidTarget, "outside fixture"));
        }
        self.calls.lock().unwrap().push(rect);
        let x = (rect.x - self.frame.origin.0) as u32;
        let y = (rect.y - self.frame.origin.1) as u32;
        Ok(image::imageops::crop_imm(&self.frame.image, x, y, rect.width, rect.height).to_image())
    }
}

#[test]
fn visual_profile_runs_managed_images_pixels_and_nested_results_on_fixture() {
    let directory = tempfile::tempdir().unwrap();
    let (store, _) = MkMacroStore::open(directory.path()).unwrap();
    let needle = MkImageRef::new("needle.png").unwrap();
    let absent = MkImageRef::new("absent.png").unwrap();
    let needle_pixels = RgbaImage::from_pixel(2, 2, Rgba([40, 50, 60, 255]));
    let absent_pixels = RgbaImage::from_pixel(2, 2, Rgba([90, 100, 110, 255]));
    for (name, pixels) in [(&needle, &needle_pixels), (&absent, &absent_pixels)] {
        store.write_captured_png(pixels, name.clone(), ImageImportChoice::SaveAs(name.clone())).unwrap();
    }

    let mut pixels = RgbaImage::from_pixel(8, 7, Rgba([0, 0, 0, 255]));
    pixels.put_pixel(1, 1, Rgba([10, 20, 30, 255]));
    for y in 0..2 {
        for x in 0..2 {
            pixels.put_pixel(3 + x, 2 + y, Rgba([40, 50, 60, 255]));
        }
    }
    let capture = Arc::new(FixtureCapture {
        frame: CapturedRegion { image: pixels, origin: (-10, -8) },
        calls: Mutex::new(Vec::new()),
    });
    let pixel_point = MkPoint { x: -9, y: -7 };
    let image_point = MkPoint { x: -6, y: -5 };
    let pixel_target = || MkCoordinateTarget::Pixel { search_id: 42, offset: Default::default() };
    let absent_search = || MkImageSearchCondition { image: absent.clone(), ..image_search() };
    let mut found_image = image_action();
    found_image.outputs = MkImageOutputs {
        found: Some("found_image".into()), point: Some("image_point".into()), ..Default::default()
    };
    let mut missing_image = image_action();
    missing_image.image = absent.clone();
    missing_image.not_found_policy = MkImageNotFoundPolicy::Continue;
    let mut breakpoint = step(11, MkAction::Delay(MkDelayPayload::default()));
    breakpoint.breakpoint = true;
    let document = MkMacroDocument {
        macros: vec![macro_with(1, vec![
            step(1, MkAction::FindPixel(MkPixelSearchPayload {
                search_id: 42, color: "#0A141E".into(), tolerance: 0, region: SearchRegion::Desktop,
                wait: MkWaitOptions { timeout_ms: 0, poll_interval_ms: 1 },
                not_found_policy: MkImageNotFoundPolicy::Fail,
                outputs: MkImageOutputs { found: Some("found_pixel".into()), point: Some("pixel_point".into()), ..Default::default() },
            })),
            step(2, MkAction::PixelCheck { target: pixel_target(), color: "#0A141E".into(), tolerance: 0 }),
            step(3, MkAction::ImageFind(found_image)),
            step(4, MkAction::If(MkCondition::All { conditions: vec![
                MkCondition::Variable {
                    name: "last_pixel_result".into(), op: MkCompareOp::Eq, value: MkValue::Boolean(true),
                },
                MkCondition::PreviousImageResult { image: Some(needle.clone()), found: true },
                MkCondition::PreviousImageResult { image: None, found: true },
                MkCondition::Any { conditions: vec![
                    MkCondition::Not { condition: Box::new(MkCondition::PixelResult {
                        target: MkCoordinateTarget::Screen { point: MkPoint { x: -10, y: -8 } },
                        color: "#0A141E".into(), tolerance: 0,
                    }) },
                    // Short-circuited, so this search must never capture.
                    MkCondition::ImageSearch { search: absent_search(), found: true },
                ] },
                MkCondition::ImageSearch { search: image_search(), found: true },
            ] })),
            step(5, MkAction::SetVariable { name: "nested_match".into(), value: MkValue::Boolean(true) }),
            step(6, MkAction::EndIf),
            step(7, MkAction::ImageFind(missing_image)),
            step(8, MkAction::If(MkCondition::All { conditions: vec![
                MkCondition::PreviousImageResult { image: Some(absent.clone()), found: false },
                MkCondition::PreviousImageResult { image: Some(needle.clone()), found: true },
                MkCondition::PreviousImageResult { image: None, found: false },
                MkCondition::Not { condition: Box::new(MkCondition::ImageSearch { search: absent_search(), found: true }) },
                MkCondition::PixelResult { target: pixel_target(), color: "#0A141E".into(), tolerance: 0 },
            ] })),
            step(9, MkAction::SetVariable { name: "miss_checked".into(), value: MkValue::Boolean(true) }),
            step(10, MkAction::EndIf), breakpoint,
        ])],
        ..Default::default()
    };
    store.save(document).unwrap();
    let baseline = store.authoring_baseline().unwrap();
    let store = Arc::new(store);
    let visual = Arc::new(ProductionVisualSearch::new(store.clone(), capture.clone()));
    let mut backends = Arc::new(FakeBackend::default()).backends();
    backends.screen = Arc::new(WindowsScreenBackend::new(
        Arc::new(FixtureGeometry { rect: capture.frame.rect() }), visual,
    ));
    let runtime = Arc::new(MacroRuntime::new(store, backends));
    for debug in [false, true] {
        let prepared = PreparedExplicitRun::compile_visual_with_arguments(
            &baseline, 1, debug, &MkInvocationSubset::Whole, Default::default(),
        ).unwrap();
        let run = runtime.start_explicit(prepared, None, || true).unwrap();
        if debug {
            let deadline = Instant::now() + Duration::from_secs(10);
            loop {
                let snapshot = runtime.snapshot();
                if snapshot.run_id == run.id() && snapshot.state == RuntimeState::Paused {
                    let vars = &snapshot.debug_variables;
                    for name in ["found_pixel", "found_image", "nested_match", "miss_checked", "last_pixel_result"] {
                        assert_eq!(vars.get(name), Some(&MkValue::Boolean(true)), "{name}");
                    }
                    assert_eq!(vars.get("pixel_point"), Some(&MkValue::Point(pixel_point)));
                    assert_eq!(vars.get("image_point"), Some(&MkValue::Point(image_point)));
                    assert_eq!(vars.get(&pixel_result_variable(42)), Some(&MkValue::Point(pixel_point)));
                    assert_eq!(vars.get(&pixel_found_variable(42)), Some(&MkValue::Boolean(true)));
                    assert_eq!(vars.get(&image_result_variable(&needle)), Some(&MkValue::Point(image_point)));
                    assert_eq!(vars.get(&image_found_variable(&needle)), Some(&MkValue::Boolean(true)));
                    assert_eq!(vars.get(&image_found_variable(&absent)), Some(&MkValue::Boolean(false)));
                    assert!(!vars.contains_key(&image_result_variable(&absent)));
                    assert_eq!(vars.get("last_image_found"), Some(&MkValue::Boolean(false)));
                    assert!(!vars.contains_key("last_image"));
                    break;
                }
                assert!(Instant::now() < deadline, "visual run did not pause: {snapshot:?}");
                std::thread::sleep(Duration::from_millis(2));
            }
            assert!(run.resume());
        }
        assert_eq!(run.0.wait_completion(Duration::from_secs(10)).unwrap().state, RuntimeState::Completed);
        let full = capture.frame.rect();
        let pixel = ScreenRect::new(pixel_point.x, pixel_point.y, 1, 1);
        let background = ScreenRect::new(-10, -8, 1, 1);
        assert_eq!(*capture.calls.lock().unwrap(), [full, pixel, full, background, full, full, full, pixel]);
        capture.calls.lock().unwrap().clear();
    }
}
