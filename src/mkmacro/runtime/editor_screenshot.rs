//! File-only screenshot authority for an explicit, whole-editor run.
use crate::mkmacro::{
    DiagnosticKind, ExecResult, ExecutionDiagnostic, MkAction, MkCompiledProgram, MkErrorPolicy,
    MkFileCollisionPolicy, MkInvocation, MkMacro, MkMacroDocument, MkScreenshotDestination,
    MkScreenshotFormat, MkScreenshotPayload, MkStep, ScreenshotFileSystem, SearchRegion,
};
use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

fn invalid(message: &str) -> ExecutionDiagnostic {
    ExecutionDiagnostic::new(DiagnosticKind::InvalidPlan, message)
}

// Keep the accepted syntax independent of the host's path parser. Ordinary
// drive-rooted paths avoid device paths, alternate streams and path traversal.
fn literal_file_path(path: &str, format: MkScreenshotFormat) -> bool {
    let bytes = path.as_bytes();
    if bytes.len() < 4
        || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':'
        || bytes[2] != b'\\'
        || path.contains("${")
    {
        return false;
    }
    if !path[3..].split('\\').all(|part| {
        if part.is_empty()
            || part.trim() != part
            || part.ends_with('.')
            || part
                .chars()
                .any(|c| c.is_control() || "<>:\"/|?*~".contains(c))
        {
            return false;
        }
        let stem = part
            .split('.')
            .next()
            .unwrap_or_default()
            .trim_end()
            .to_ascii_uppercase();
        let reserved = matches!(
            stem.as_str(),
            "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
        );
        let port = stem
            .strip_prefix("COM")
            .or_else(|| stem.strip_prefix("LPT"));
        !reserved
            && !port.is_some_and(|suffix| {
                matches!(
                    suffix,
                    "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                )
            })
    }) {
        return false;
    }
    let Some((_, extension)) = path.rsplit_once('.') else {
        return false;
    };
    match format {
        MkScreenshotFormat::Png => extension.eq_ignore_ascii_case("png"),
        MkScreenshotFormat::Jpeg => {
            extension.eq_ignore_ascii_case("jpg") || extension.eq_ignore_ascii_case("jpeg")
        }
        MkScreenshotFormat::Bmp => extension.eq_ignore_ascii_case("bmp"),
    }
}

pub(super) fn validate_payload(payload: &MkScreenshotPayload) -> ExecResult {
    if payload.destination != MkScreenshotDestination::File
        || !matches!(
            payload.collision,
            MkFileCollisionPolicy::Error | MkFileCollisionPolicy::Unique
        )
    {
        return Err(invalid(
            "Screenshot runs require file-only output without overwrite.",
        ));
    }
    if !matches!(&payload.region, SearchRegion::Rectangle { rect } if rect.validate_capture().is_ok())
    {
        return Err(invalid("Screenshot runs require a valid fixed rectangle."));
    }
    if !payload
        .path
        .as_deref()
        .is_some_and(|path| literal_file_path(path, payload.format))
    {
        return Err(invalid(
            "Screenshot runs require a literal absolute Windows file path with an extension matching the format.",
        ));
    }
    Ok(())
}

fn check_step(step: &MkStep) -> ExecResult {
    match &step.action {
        MkAction::Delay(_) | MkAction::SetVariable { .. } | MkAction::WindowWait(_) => Ok(()),
        MkAction::CaptureScreenshot(payload)
            if step.enabled && matches!(step.on_error, MkErrorPolicy::Stop) =>
        {
            validate_payload(payload)
        }
        _ => Err(invalid(
            "Screenshot runs allow only delay, set variable, window wait, and enabled file screenshots that stop on error.",
        )),
    }
}

pub(super) fn check(document: &MkMacroDocument, id: u64) -> ExecResult {
    let mut matching = document.macros.iter().filter(|item| item.id == id);
    let Some(root) = matching.next().filter(|item| item.enabled) else {
        return Err(invalid("Select an enabled macro."));
    };
    if matching.next().is_some() || !root.signature.outputs.is_empty() {
        return Err(invalid(
            "Screenshot runs require an unambiguous macro without unbound outputs.",
        ));
    }
    let mut has_screenshot = false;
    for step in &root.steps {
        check_step(step).map_err(|error| error.context("step_id", step.id.to_string()))?;
        has_screenshot |= matches!(step.action, MkAction::CaptureScreenshot(_));
    }
    if !has_screenshot {
        return Err(invalid("The macro has no file screenshot actions."));
    }
    Ok(())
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
    for instruction in plan.instructions.iter() {
        check_step(&instruction.step)
            .map_err(|error| error.context("step_id", instruction.step.id.to_string()))?;
    }
    Ok((root.clone(), program))
}

/// Check cancellation immediately before crossing the file publication boundary.
pub(super) struct ControlledFiles {
    pub(super) files: Arc<dyn super::EditorScreenshotFiles>,
    pub(super) control: Arc<super::RunControl>,
}
impl ScreenshotFileSystem for ControlledFiles {
    fn write_transactional(
        &self,
        path: &Path,
        bytes: &[u8],
        collision: MkFileCollisionPolicy,
    ) -> ExecResult<PathBuf> {
        self.control.checkpoint()?;
        self.files
            .write_transactional(path, bytes, collision, &|| !self.control.is_stopped())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mkmacro::{
        Backends, MkMacroStore, ScreenCaptureBackend, ScreenRect, ScreenshotEncoder,
        runtime::{InvocationSource, MacroRuntime, PreparedExplicitRun, RuntimeState},
    };
    use image::RgbaImage;
    use std::{sync::Mutex, time::Duration};

    fn payload() -> MkScreenshotPayload {
        MkScreenshotPayload {
            region: SearchRegion::Rectangle {
                rect: ScreenRect::new(-2, 3, 2, 1),
            },
            destination: MkScreenshotDestination::File,
            path: Some(r"C:\fixtures\shot.png".into()),
            format: MkScreenshotFormat::Png,
            collision: MkFileCollisionPolicy::Error,
            path_output: None,
        }
    }
    fn document() -> MkMacroDocument {
        MkMacroDocument {
            macros: vec![MkMacro {
                id: 1,
                name: "Screenshot fixture".into(),
                enabled: true,
                description: String::new(),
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
                    action: MkAction::CaptureScreenshot(payload()),
                }],
            }],
            ..Default::default()
        }
    }

    #[test]
    fn rejects_other_destinations_regions_paths_and_effects() {
        assert!(check(&document(), 1).is_ok());
        let mut invalid = Vec::new();
        for destination in [
            MkScreenshotDestination::Clipboard,
            MkScreenshotDestination::Both,
        ] {
            let mut p = payload();
            p.destination = destination;
            invalid.push(p);
        }
        let mut p = payload();
        p.collision = MkFileCollisionPolicy::Overwrite;
        invalid.push(p);
        let mut p = payload();
        p.region = SearchRegion::Desktop;
        invalid.push(p);
        let mut p = payload();
        p.region = SearchRegion::Rectangle {
            rect: ScreenRect::new(0, 0, 0, 1),
        };
        invalid.push(p);
        for path in [
            r"relative.png",
            r"C:\a\..\shot.png",
            r"C:\${name}.png",
            r"C:\NUL.png",
            r"C:\a.png:stream",
            r"\\server\share\shot.png",
            r"C:\shot.jpg",
        ] {
            let mut p = payload();
            p.path = Some(path.into());
            invalid.push(p);
        }
        for p in invalid {
            assert!(validate_payload(&p).is_err(), "{p:?}");
            let mut doc = document();
            doc.macros[0].steps[0].action = MkAction::CaptureScreenshot(p);
            assert!(compile(&doc, 1).is_err());
        }
        for action in [
            MkAction::CallMacro(Default::default()),
            MkAction::MouseDown(crate::mkmacro::MkMouseButton::Left),
            MkAction::EndIf,
        ] {
            let mut doc = document();
            doc.macros[0].steps[0].action = action;
            doc.macros[0].steps[0].enabled = false;
            assert!(check(&doc, 1).is_err());
        }
        let mut doc = document();
        doc.macros[0].steps[0].on_error = MkErrorPolicy::Continue;
        assert!(check(&doc, 1).is_err());
        for (format, path) in [
            (MkScreenshotFormat::Jpeg, r"D:\a.JPEG"),
            (MkScreenshotFormat::Bmp, r"D:\a.bmp"),
        ] {
            let mut p = payload();
            p.format = format;
            p.path = Some(path.into());
            assert!(validate_payload(&p).is_ok());
        }
    }

    struct Capture(Mutex<usize>);
    impl ScreenCaptureBackend for Capture {
        fn virtual_desktop(&self) -> ExecResult<ScreenRect> {
            Ok(ScreenRect::new(-10, 0, 20, 10))
        }
        fn region_bounds(&self, region: &SearchRegion) -> ExecResult<ScreenRect> {
            match region {
                SearchRegion::Rectangle { rect } => Ok(*rect),
                _ => Err(invalid("unexpected region")),
            }
        }
        fn capture_rect(&self, rect: ScreenRect, _: &dyn Fn() -> bool) -> ExecResult<RgbaImage> {
            *self.0.lock().unwrap() += 1;
            Ok(RgbaImage::new(rect.width, rect.height))
        }
    }
    struct Encoder;
    impl ScreenshotEncoder for Encoder {
        fn encode(
            &self,
            _: &crate::mkmacro::CapturedRegion,
            _: MkScreenshotFormat,
        ) -> ExecResult<Vec<u8>> {
            Ok(vec![1])
        }
    }
    #[derive(Default)]
    struct Files(Mutex<Vec<PathBuf>>);
    impl ScreenshotFileSystem for Files {
        fn write_transactional(
            &self,
            path: &Path,
            _: &[u8],
            _: MkFileCollisionPolicy,
        ) -> ExecResult<PathBuf> {
            self.0.lock().unwrap().push(path.into());
            Ok(path.into())
        }
    }
    impl super::super::EditorScreenshotFiles for Files {
        fn write_transactional(
            &self,
            path: &Path,
            _: &[u8],
            _: MkFileCollisionPolicy,
            current: &dyn Fn() -> bool,
        ) -> ExecResult<PathBuf> {
            if !current() {
                return Err(crate::mkmacro::cancelled_error());
            }
            self.0.lock().unwrap().push(path.into());
            Ok(path.into())
        }
    }

    #[test]
    fn stopped_screenshot_never_reaches_the_file_sink() {
        let files = Arc::new(Files::default());
        let control = Arc::new(crate::mkmacro::RunControl::default());
        control.reset();
        control.stop();
        let sink = ControlledFiles {
            files: files.clone(),
            control,
        };
        let result =
            sink.write_transactional(Path::new("unused.png"), &[1], MkFileCollisionPolicy::Error);
        assert_eq!(result.unwrap_err().kind, DiagnosticKind::Cancelled);
        assert!(files.0.lock().unwrap().is_empty());
    }

    struct StopDuringPublication(Arc<crate::mkmacro::RunControl>);
    impl super::super::EditorScreenshotFiles for StopDuringPublication {
        fn write_transactional(
            &self,
            _: &Path,
            _: &[u8],
            _: MkFileCollisionPolicy,
            current: &dyn Fn() -> bool,
        ) -> ExecResult<PathBuf> {
            assert!(current());
            self.0.stop();
            assert!(!current());
            Err(crate::mkmacro::cancelled_error())
        }
    }

    #[test]
    fn file_sink_observes_cancellation_during_publication() {
        let control = Arc::new(crate::mkmacro::RunControl::default());
        control.reset();
        let sink = ControlledFiles {
            files: Arc::new(StopDuringPublication(control.clone())),
            control,
        };
        assert_eq!(
            sink.write_transactional(Path::new("unused.png"), &[1], MkFileCollisionPolicy::Error)
                .unwrap_err()
                .kind,
            DiagnosticKind::Cancelled
        );
    }

    #[test]
    fn explicit_run_uses_only_its_files_and_rejects_other_sources() {
        let dir = tempfile::tempdir().unwrap();
        let (store, _) = MkMacroStore::open(dir.path()).unwrap();
        store.save(document()).unwrap();
        let baseline = store.authoring_baseline().unwrap();
        let capture = Arc::new(Capture(Mutex::new(0)));
        let files = Arc::new(Files::default());
        let mut backends = Backends::unsupported();
        let unrelated = Arc::new(Files::default());
        backends.screenshot_files = unrelated.clone();
        backends.screenshot_capture = capture.clone();
        backends.screenshot_encoder = Arc::new(Encoder);
        let runtime = Arc::new(MacroRuntime::new(Arc::new(store), backends));
        let prepare = || {
            PreparedExplicitRun::compile_editor_screenshot_with_backend(
                &baseline,
                1,
                false,
                Default::default(),
                files.clone(),
            )
            .unwrap()
        };
        assert!(PreparedExplicitRun::required_kind(&document(), 1).is_err());
        for source in [
            InvocationSource::Hotkey,
            InvocationSource::HotFolder,
            InvocationSource::RecordingPreview,
            InvocationSource::LauncherCommand,
            InvocationSource::UnclassifiedApi,
        ] {
            assert!(
                runtime
                    .start_explicit_with_source(prepare(), None, || true, source)
                    .is_err()
            );
        }
        assert_eq!(*capture.0.lock().unwrap(), 0);
        let run = runtime.start_explicit(prepare(), None, || true).unwrap();
        assert_eq!(
            run.0
                .wait_completion(Duration::from_secs(10))
                .unwrap()
                .state,
            RuntimeState::Completed
        );
        assert_eq!(*capture.0.lock().unwrap(), 1);
        assert!(unrelated.0.lock().unwrap().is_empty());
        assert_eq!(
            *files.0.lock().unwrap(),
            vec![PathBuf::from(r"C:\fixtures\shot.png")]
        );
    }
}
