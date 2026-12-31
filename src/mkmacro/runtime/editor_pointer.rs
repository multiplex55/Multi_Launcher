//! Restricted, foreground-checked pointer runs from the GPUI editor.
use crate::mkmacro::{
    DiagnosticKind, ExecResult, ExecutionDiagnostic, MkAction, MkCompiledProgram,
    MkCoordinateTarget, MkErrorPolicy, MkImageNotFoundPolicy, MkInvocation, MkMacro,
    MkMacroDocument, MkMouseButton, MkMouseScrollAxis, MkOcrMatchMode, MkPoint, MkStep,
    MkWaitOptions, RuntimeVariables, ScreenBackend, ScreenRect, SearchRegion,
};
use std::sync::Arc;
mod visual;

/// A visual result expires on any pause, even when playback has resumed.
pub(super) fn uninterrupted_current(
    current: crate::mkmacro::input::KeyboardRunGuard,
    control: Arc<super::RunControl>,
) -> crate::mkmacro::input::KeyboardRunGuard {
    let generation = control.uninterrupted_generation();
    let lifetime = control.frontend_lifetime();
    Arc::new(move || {
        let fresh = || {
            generation.is_some()
                && control.uninterrupted_generation() == generation
                && lifetime.upgrade().is_some()
        };
        fresh() && current() && fresh()
    })
}

pub(super) fn capture(
    target: crate::active_window::ExternalKeyboardTarget,
    current: crate::mkmacro::input::KeyboardRunGuard,
    control: Arc<super::RunControl>,
    rect: ScreenRect,
) -> Arc<dyn crate::mkmacro::ScreenCaptureBackend> {
    visual::capture(target, current, control, rect)
}

fn visual_wait(wait: &MkWaitOptions) -> bool {
    (1..=5_000).contains(&wait.timeout_ms) && (50..=5_000).contains(&wait.poll_interval_ms)
}

pub(super) fn visual_region(step: &MkStep) -> ExecResult<Option<ScreenRect>> {
    match &step.action {
        MkAction::ImageClick(p) => visual::checked_rect(&p.region).map(Some),
        MkAction::OcrClickText(p) => visual::checked_rect(&p.search.region).map(Some),
        _ => Ok(None),
    }
}

fn invalid(message: &str) -> ExecutionDiagnostic {
    ExecutionDiagnostic::new(DiagnosticKind::InvalidPlan, message)
}

fn check_step_metadata(step: &MkStep) -> ExecResult {
    if !step.enabled
        || step.repeat != 1
        || step.delay_after_ms != 0
        || !matches!(step.on_error, MkErrorPolicy::Stop)
    {
        return Err(invalid(
            "Each pointer step must be enabled, unrepeated, untimed, and use Stop on error.",
        ));
    }
    Ok(())
}

fn check_step(step: &MkStep) -> ExecResult {
    check_step_metadata(step)?;
    match &step.action {
        MkAction::MouseMove(p)
            if p.duration_ms == 0 && matches!(p.target, MkCoordinateTarget::Screen { .. }) =>
        {
            Ok(())
        }
        MkAction::MouseClick(p)
            if p.button == MkMouseButton::Left
                && p.clicks == 1
                && matches!(p.target, MkCoordinateTarget::Screen { .. }) =>
        {
            Ok(())
        }
        MkAction::ClickWithinRegion(p) if p.button == MkMouseButton::Left && p.clicks == 1 => {
            crate::mkmacro::usable_region(p.rect, p.edge_padding_px).map(|_| ())
        }
        MkAction::ImageClick(p)
            if p.image.is_valid_filename()
                && !p.image.filename().contains("${")
                && p.not_found_policy == MkImageNotFoundPolicy::Fail
                && visual_wait(&p.wait) =>
        {
            visual::checked_rect(&p.region).map(|_| ())
        }
        MkAction::OcrClickText(p)
            if p.button == MkMouseButton::Left
                && p.clicks == 1
                && p.x_offset == 0
                && p.y_offset == 0
                && !p.search.text.trim().is_empty()
                && !p.search.text.contains("${")
                && p.search.match_mode != MkOcrMatchMode::Regex
                && p.not_found_policy == MkImageNotFoundPolicy::Fail
                && visual_wait(&p.wait) =>
        {
            visual::checked_rect(&p.search.region).map(|_| ())
        }
        _ => Err(invalid(
            "Pointer runs require an instant screen move or one left click at a fixed point, small fixed rectangle, or literal image/OCR match in a small fixed rectangle with a finite wait and no offsets.",
        )),
    }
}

fn instant_screen_move(step: &MkStep) -> bool {
    matches!(&step.action, MkAction::MouseMove(p)
        if p.duration_ms == 0 && matches!(p.target, MkCoordinateTarget::Screen { .. }))
}

fn bounded_drag(step: &MkStep) -> bool {
    let MkAction::MouseDrag(p) = &step.action else {
        return false;
    };
    let (MkCoordinateTarget::Screen { point: from }, MkCoordinateTarget::Screen { point: to }) =
        (&p.from, &p.to)
    else {
        return false;
    };
    if p.duration_ms != 0
        || p.button != MkMouseButton::Left
        || from == to
        || from.x.max(to.x) == i32::MAX
        || from.y.max(to.y) == i32::MAX
    {
        return false;
    }
    let (Some(width), Some(height)) = (
        from.x.abs_diff(to.x).checked_add(1),
        from.y.abs_diff(to.y).checked_add(1),
    ) else {
        return false;
    };
    u64::from(width) * u64::from(height) <= 16_384
}

/// Classify the complete source or compiled sequence. Multi-step forms are
/// admitted only as a unit so no standalone button or wheel action can run.
pub(super) fn pointer_mode(steps: &[MkStep]) -> ExecResult<crate::mkmacro::input::PointerMode> {
    use crate::mkmacro::input::PointerMode;
    for step in steps {
        check_step_metadata(step)?;
    }
    match steps {
        [step] if bounded_drag(step) => Ok(PointerMode::Drag),
        [step] if matches!(step.action, MkAction::MouseDrag(_)) => Err(invalid(
            "Use an instant left drag between distinct Screen points in a rectangle of at most 16,384 pixels.",
        )),
        [step] if matches!(step.action, MkAction::MouseDown(_) | MkAction::MouseUp(_)) => Err(
            invalid("Start with an instant Screen move, then add Left Down and Left Up together."),
        ),
        [step] if matches!(step.action, MkAction::MouseScroll { .. }) => Err(invalid(
            "Start with an instant Screen move, then add one vertical wheel step (+120 or -120).",
        )),
        [step] => check_step(step).map(|_| PointerMode::Standard),
        [move_step, down, up]
            if instant_screen_move(move_step)
                && matches!(down.action, MkAction::MouseDown(MkMouseButton::Left))
                && matches!(up.action, MkAction::MouseUp(MkMouseButton::Left)) =>
        {
            Ok(PointerMode::Tap)
        }
        [move_step, scroll]
            if instant_screen_move(move_step)
                && matches!(
                    scroll.action,
                    MkAction::MouseScroll {
                        axis: MkMouseScrollAxis::Vertical,
                        i32_delta: 120 | -120
                    }
                ) =>
        {
            Ok(PointerMode::Scroll)
        }
        _ => Err(invalid(
            "Pointer runs require one supported action, an instant move followed by a left down/up pair, or an instant move followed by one vertical wheel step.",
        )),
    }
}

pub(super) fn check(document: &MkMacroDocument, id: u64) -> ExecResult {
    let mut matching = document.macros.iter().filter(|item| item.id == id);
    let Some(root) = matching.next().filter(|item| item.enabled) else {
        return Err(invalid("Select an enabled macro."));
    };
    if matching.next().is_some()
        || !root.signature.parameters.is_empty()
        || !root.signature.outputs.is_empty()
        || root.playback.random_offset_px != 0
        || root.playback.random_delay_ms != 0
    {
        return Err(invalid(
            "Pointer runs require one unambiguous whole macro without parameters, outputs, or random playback.",
        ));
    }
    pointer_mode(&root.steps).map(|_| ())
}

pub(super) fn compile(
    document: &MkMacroDocument,
    id: u64,
) -> ExecResult<(MkMacro, MkCompiledProgram)> {
    check(document, id)?;
    let root = document
        .macros
        .iter()
        .find(|item| item.id == id)
        .ok_or_else(|| invalid("The selected macro is missing."))?;
    let program =
        crate::mkmacro::invocation::compile_invocation_program(document, &MkInvocation::new(id))?;
    let plan = program
        .plan(id)
        .ok_or_else(|| invalid("The selected macro plan is missing."))?;
    let compiled: Vec<_> = plan
        .instructions
        .iter()
        .map(|row| row.step.as_ref().clone())
        .collect();
    let source_mode = pointer_mode(&root.steps)?;
    let compiled_mode = pointer_mode(&compiled)?;
    if std::mem::discriminant(&source_mode) != std::mem::discriminant(&compiled_mode)
        || compiled != root.steps
    {
        return Err(invalid(
            "The compiled pointer plan differs from the reviewed steps.",
        ));
    }
    Ok((root.clone(), program))
}

/// Reject platform clamping so a requested point cannot silently become a
/// different click. Pointer submission independently checks the target window.
pub(super) struct StrictScreen(pub(super) Arc<dyn ScreenBackend>);
impl ScreenBackend for StrictScreen {
    fn resolve(
        &self,
        target: &MkCoordinateTarget,
        variables: &RuntimeVariables,
    ) -> ExecResult<MkPoint> {
        if !matches!(target, MkCoordinateTarget::Screen { .. }) {
            return Err(invalid("Pointer runs require a literal screen point."));
        }
        self.0.resolve(target, variables)
    }
    fn finalize_point(&self, point: MkPoint) -> ExecResult<MkPoint> {
        if self.0.finalize_point(point)? != point {
            return Err(invalid(
                "The pointer point lies outside the virtual desktop.",
            ));
        }
        Ok(point)
    }
    fn find_image(
        &self,
        _: u64,
        _: &crate::mkmacro::MkImagePayload,
    ) -> ExecResult<Option<MkPoint>> {
        Err(invalid("Image lookup is unavailable in pointer runs."))
    }
    fn pixel_matches(
        &self,
        _: &MkCoordinateTarget,
        _: &str,
        _: u8,
        _: &RuntimeVariables,
    ) -> ExecResult<bool> {
        Err(invalid("Pixel lookup is unavailable in pointer runs."))
    }
}

pub(super) struct VisualScreen {
    pub(super) strict: StrictScreen,
    pub(super) visual: crate::mkmacro::image_search::ProductionVisualSearch,
    pub(super) control: Arc<super::RunControl>,
    pub(super) rect: ScreenRect,
    pub(super) current: crate::mkmacro::input::KeyboardRunGuard,
}

impl ScreenBackend for VisualScreen {
    fn resolve(
        &self,
        target: &MkCoordinateTarget,
        variables: &RuntimeVariables,
    ) -> ExecResult<MkPoint> {
        self.strict.resolve(target, variables)
    }
    fn finalize_point(&self, point: MkPoint) -> ExecResult<MkPoint> {
        if !(self.current)() {
            return Err(crate::mkmacro::cancelled_error());
        }
        if !self.rect.contains(ScreenRect::new(point.x, point.y, 1, 1)) {
            return Err(invalid(
                "The visual result lies outside the reviewed rectangle.",
            ));
        }
        self.strict.finalize_point(point)
    }
    fn find_image(
        &self,
        macro_id: u64,
        payload: &crate::mkmacro::MkImagePayload,
    ) -> ExecResult<Option<MkPoint>> {
        let found = self.visual.search_cancellable(macro_id, payload, &|| {
            self.control.is_stopped() || !(self.current)()
        })?;
        found
            .map(|matched| self.finalize_point(matched.point))
            .transpose()
    }
    fn pixel_matches(
        &self,
        _: &MkCoordinateTarget,
        _: &str,
        _: u8,
        _: &RuntimeVariables,
    ) -> ExecResult<bool> {
        Err(invalid("Pixel lookup is unavailable in pointer runs."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mkmacro::{MkMouseDragPayload, MkMouseMovePayload, MkMousePayload, ScreenRect};

    struct TestClock(std::sync::atomic::AtomicU64);
    impl crate::mkmacro::executor::MonotonicClock for TestClock {
        fn monotonic_now(&self) -> std::time::Duration {
            std::time::Duration::from_millis(self.0.load(std::sync::atomic::Ordering::SeqCst))
        }
        fn wall_now(&self) -> std::time::SystemTime {
            std::time::UNIX_EPOCH
        }
    }

    #[test]
    fn visual_authority_expires_on_pause_and_stays_expired_after_resume() {
        use std::sync::atomic::Ordering;
        let clock = Arc::new(TestClock(0.into()));
        let control = Arc::new(super::super::RunControl::default());
        control.reset_with_clock(clock.clone());
        let current = uninterrupted_current(Arc::new(|| true), control.clone());
        assert!(current());
        control.pause();
        clock.0.store(10, Ordering::SeqCst);
        assert!(!current());
        control.resume();
        assert!(!current());
        let renewed = uninterrupted_current(Arc::new(|| true), control.clone());
        assert!(renewed());
        control.pause();
        control.resume();
        assert!(
            !renewed(),
            "a zero-duration pause still invalidates the match"
        );
        let renewed = uninterrupted_current(Arc::new(|| true), control.clone());
        assert!(renewed());
        control.stop();
        assert!(!renewed());
        control.reset();
        assert!(!current(), "a replacement run cannot revive an old match");
    }

    fn click() -> MkAction {
        MkAction::MouseClick(MkMousePayload {
            target: MkCoordinateTarget::Screen {
                point: MkPoint { x: -8, y: 4 },
            },
            button: MkMouseButton::Left,
            clicks: 1,
        })
    }
    fn document(action: MkAction) -> MkMacroDocument {
        MkMacroDocument {
            macros: vec![MkMacro {
                id: 1,
                name: "Pointer fixture".into(),
                description: String::new(),
                enabled: true,
                hotkey: None,
                hotkey_scope: Default::default(),
                folder_id: None,
                playback: Default::default(),
                signature: Default::default(),
                steps: vec![MkStep {
                    id: 1,
                    enabled: true,
                    breakpoint: false,
                    repeat: 1,
                    delay_after_ms: 0,
                    on_error: Default::default(),
                    metadata: Default::default(),
                    action,
                }],
            }],
            ..Default::default()
        }
    }

    #[test]
    fn admits_only_single_static_pointer_step() {
        assert!(compile(&document(click()), 1).is_ok());
        let point = MkPoint { x: 2, y: 3 };
        let screen = MkCoordinateTarget::Screen { point };
        assert!(
            compile(
                &document(MkAction::MouseMove(MkMouseMovePayload {
                    target: screen.clone(),
                    duration_ms: 0,
                })),
                1
            )
            .is_ok()
        );
        let rejected = [
            MkAction::MouseMove(MkMouseMovePayload {
                target: screen.clone(),
                duration_ms: 10,
            }),
            MkAction::MouseClick(MkMousePayload {
                target: MkCoordinateTarget::CurrentPosition,
                button: MkMouseButton::Left,
                clicks: 1,
            }),
            MkAction::MouseClick(MkMousePayload {
                target: screen.clone(),
                button: MkMouseButton::Right,
                clicks: 1,
            }),
            MkAction::MouseClick(MkMousePayload {
                target: screen.clone(),
                button: MkMouseButton::Left,
                clicks: 2,
            }),
            MkAction::MouseDrag(MkMouseDragPayload {
                from: screen.clone(),
                to: screen,
                button: MkMouseButton::Left,
                duration_ms: 1,
            }),
            MkAction::MouseDown(MkMouseButton::Left),
        ];
        for action in rejected {
            assert!(check(&document(action), 1).is_err());
        }
        let mut doc = document(click());
        doc.macros[0].playback.random_offset_px = 1;
        assert!(check(&doc, 1).is_err());
        doc.macros[0].playback.random_offset_px = 0;
        doc.macros[0].steps[0].repeat = 2;
        assert!(check(&doc, 1).is_err());
        doc.macros[0].steps[0].repeat = 1;
        doc.macros[0].steps[0].on_error = MkErrorPolicy::Continue;
        assert!(check(&doc, 1).is_err());
        doc.macros[0].steps[0].on_error = MkErrorPolicy::Stop;
        doc.macros[0].steps[0].enabled = false;
        assert!(check(&doc, 1).is_err());
    }

    #[test]
    fn admits_only_complete_pointer_sequences() {
        use crate::mkmacro::input::PointerMode;
        let target = MkCoordinateTarget::Screen {
            point: MkPoint { x: 4, y: 5 },
        };
        let movement = MkAction::MouseMove(MkMouseMovePayload {
            target: target.clone(),
            duration_ms: 0,
        });
        let down = MkAction::MouseDown(MkMouseButton::Left);
        let up = MkAction::MouseUp(MkMouseButton::Left);
        let wheel = MkAction::MouseScroll {
            axis: MkMouseScrollAxis::Vertical,
            i32_delta: -120,
        };
        let drag = MkAction::MouseDrag(MkMouseDragPayload {
            from: target.clone(),
            to: MkCoordinateTarget::Screen {
                point: MkPoint { x: 6, y: 5 },
            },
            button: MkMouseButton::Left,
            duration_ms: 0,
        });
        let sequence = |actions: Vec<MkAction>| {
            let mut doc = document(click());
            let template = doc.macros[0].steps[0].clone();
            doc.macros[0].steps = actions
                .into_iter()
                .enumerate()
                .map(|(index, action)| {
                    let mut step = template.clone();
                    step.id = index as u64 + 1;
                    step.action = action;
                    step
                })
                .collect();
            doc
        };
        let mut stationary = drag.clone();
        if let MkAction::MouseDrag(payload) = &mut stationary {
            payload.to = target.clone();
        }
        for (action, hint) in [
            (stationary, "distinct Screen points"),
            (down.clone(), "Left Down and Left Up"),
            (up.clone(), "Left Down and Left Up"),
            (wheel.clone(), "vertical wheel step"),
        ] {
            let doc = sequence(vec![action]);
            let error = check(&doc, 1).unwrap_err();
            assert!(error.message.contains(hint));
        }
        let doc = sequence(vec![drag]);
        assert!(matches!(
            pointer_mode(&doc.macros[0].steps),
            Ok(PointerMode::Drag)
        ));
        assert!(compile(&doc, 1).is_ok());
        let doc = sequence(vec![movement.clone(), down.clone(), up.clone()]);
        assert!(matches!(
            pointer_mode(&doc.macros[0].steps),
            Ok(PointerMode::Tap)
        ));
        assert!(compile(&doc, 1).is_ok());
        let doc = sequence(vec![movement.clone(), wheel.clone()]);
        assert!(matches!(
            pointer_mode(&doc.macros[0].steps),
            Ok(PointerMode::Scroll)
        ));
        assert!(compile(&doc, 1).is_ok());
        for actions in [
            vec![MkAction::MouseDrag(MkMouseDragPayload {
                from: target.clone(),
                to: target.clone(),
                button: MkMouseButton::Left,
                duration_ms: 0,
            })],
            vec![MkAction::MouseDrag(MkMouseDragPayload {
                from: target.clone(),
                to: MkCoordinateTarget::Screen {
                    point: MkPoint { x: 200, y: 200 },
                },
                button: MkMouseButton::Left,
                duration_ms: 0,
            })],
            vec![down.clone()],
            vec![up.clone()],
            vec![wheel.clone()],
            vec![movement.clone(), down.clone()],
            vec![movement.clone(), up, down],
            vec![
                movement.clone(),
                MkAction::MouseScroll {
                    axis: MkMouseScrollAxis::Horizontal,
                    i32_delta: 120,
                },
            ],
            vec![
                movement.clone(),
                MkAction::MouseScroll {
                    axis: MkMouseScrollAxis::Vertical,
                    i32_delta: 1,
                },
            ],
            vec![movement.clone(), wheel, movement],
        ] {
            assert!(check(&sequence(actions), 1).is_err());
        }
        let mut doc = sequence(vec![click()]);
        doc.macros[0].steps[0].delay_after_ms = 1;
        assert!(check(&doc, 1).is_err());
    }

    #[test]
    fn rejects_invalid_click_rectangles() {
        let mut payload = crate::mkmacro::MkClickWithinRegionPayload {
            rect: ScreenRect::new(0, 0, 3, 3),
            button: MkMouseButton::Left,
            clicks: 1,
            edge_padding_px: 1,
        };
        assert!(check(&document(MkAction::ClickWithinRegion(payload.clone())), 1).is_ok());
        payload.rect = ScreenRect::new(0, 0, 2, 2);
        let doc = document(MkAction::ClickWithinRegion(payload));
        assert!(check(&doc, 1).is_err());
    }

    #[test]
    fn visual_clicks_require_a_small_fixed_literal_search() {
        use crate::mkmacro::{MkImagePayload, MkImageRef, MkOcrClickPayload};
        let rect = SearchRegion::Rectangle {
            rect: ScreenRect::new(-10, 5, 64, 64),
        };
        let mut image = MkImagePayload {
            image: MkImageRef::from_filename("fixture.png"),
            wait: Default::default(),
            region: rect.clone(),
            tolerance: 0,
            alpha: Default::default(),
            return_point: Default::default(),
            not_found_policy: MkImageNotFoundPolicy::Fail,
            outputs: Default::default(),
        };
        assert!(check(&document(MkAction::ImageClick(image.clone())), 1).is_ok());
        image.region = SearchRegion::Rectangle {
            rect: ScreenRect::new(0, 0, 129, 128),
        };
        assert!(check(&document(MkAction::ImageClick(image.clone())), 1).is_err());
        image.region = SearchRegion::Desktop;
        assert!(check(&document(MkAction::ImageClick(image.clone())), 1).is_err());
        image.region = rect.clone();
        image.wait.timeout_ms = 0;
        assert!(check(&document(MkAction::ImageClick(image)), 1).is_err());

        let mut ocr = MkOcrClickPayload::default();
        ocr.search.region = rect;
        ocr.search.text = "fixture".into();
        assert!(check(&document(MkAction::OcrClickText(ocr.clone())), 1).is_ok());
        ocr.x_offset = 1;
        assert!(check(&document(MkAction::OcrClickText(ocr.clone())), 1).is_err());
        ocr.x_offset = 0;
        ocr.search.text = "${value}".into();
        assert!(check(&document(MkAction::OcrClickText(ocr.clone())), 1).is_err());
        ocr.search.text = "fixture".into();
        ocr.wait.poll_interval_ms = 1;
        assert!(check(&document(MkAction::OcrClickText(ocr)), 1).is_err());
    }

    #[test]
    fn pointer_authority_cannot_be_started_by_other_sources() {
        use super::super::{InvocationSource, MacroRuntime, PreparedExplicitRun};
        use crate::mkmacro::{Backends, MkMacroStore};
        let directory = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(directory.path()).unwrap();
        store.save(document(click())).unwrap();
        let baseline = store.authoring_baseline().unwrap();
        let runtime = Arc::new(MacroRuntime::new(Arc::new(store), Backends::unsupported()));
        assert!(PreparedExplicitRun::required_kind(baseline.document(), 1).is_err());
        for source in [
            InvocationSource::Hotkey,
            InvocationSource::HotFolder,
            InvocationSource::RecordingPreview,
            InvocationSource::LauncherCommand,
            InvocationSource::UnclassifiedApi,
        ] {
            let prepared = PreparedExplicitRun::from_editor_pointer_saved(&baseline, 1).unwrap();
            let error = runtime
                .start_explicit_with_source(prepared, None, || true, source)
                .err()
                .expect("only a macro editor run can request pointer input");
            assert_eq!(error.kind, DiagnosticKind::InvalidPlan);
            assert!(error.message.contains("Input authority"));
        }
    }
}
