//! Restricted, foreground-checked pointer runs from the GPUI editor.
use crate::mkmacro::{
    DiagnosticKind, ExecResult, ExecutionDiagnostic, MkAction, MkCompiledProgram,
    MkCoordinateTarget, MkErrorPolicy, MkInvocation, MkMacro, MkMacroDocument, MkMouseButton,
    MkPoint, MkStep, RuntimeVariables, ScreenBackend,
};
use std::sync::Arc;

fn invalid(message: &str) -> ExecutionDiagnostic {
    ExecutionDiagnostic::new(DiagnosticKind::InvalidPlan, message)
}

fn check_step(step: &MkStep) -> ExecResult {
    if !step.enabled
        || step.repeat != 1
        || step.delay_after_ms != 0
        || !matches!(step.on_error, MkErrorPolicy::Stop)
    {
        return Err(invalid(
            "Pointer runs require one enabled, unrepeated step with Stop on error.",
        ));
    }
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
        _ => Err(invalid(
            "Pointer runs support an instant screen move or one left click at a fixed screen point or within a rectangle.",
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
        || root.steps.len() != 1
        || root.playback.random_offset_px != 0
        || root.playback.random_delay_ms != 0
    {
        return Err(invalid(
            "Pointer runs require one unambiguous whole macro without parameters, outputs, or random playback.",
        ));
    }
    check_step(&root.steps[0])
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
    if plan.instructions.len() != 1 {
        return Err(invalid("The pointer plan must contain exactly one step."));
    }
    check_step(&plan.instructions[0].step)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mkmacro::{MkMouseDragPayload, MkMouseMovePayload, MkMousePayload, ScreenRect};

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
                duration_ms: 0,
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
            assert!(error.message.contains("Pointer authority"));
        }
    }
}
