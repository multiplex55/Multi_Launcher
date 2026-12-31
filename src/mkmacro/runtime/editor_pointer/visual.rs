//! Restrict visual pointer searches to one approved physical rectangle.
use crate::{
    active_window::ExternalKeyboardTarget,
    mkmacro::{
        DiagnosticKind, ExecResult, ExecutionDiagnostic, RunControl, ScreenCaptureBackend,
        ScreenRect, SearchRegion, cancelled_error, input::KeyboardRunGuard,
    },
};
use image::RgbaImage;
use std::sync::Arc;

fn invalid() -> ExecutionDiagnostic {
    ExecutionDiagnostic::new(
        DiagnosticKind::InvalidTarget,
        "Pointer searches require the approved editor rectangle of at most 16384 pixels.",
    )
}

pub(super) fn checked_rect(region: &SearchRegion) -> ExecResult<ScreenRect> {
    let SearchRegion::Rectangle { rect } = region else {
        return Err(invalid());
    };
    rect.validate_capture().map_err(|_| invalid())?;
    if u64::from(rect.width) * u64::from(rect.height) > 16_384 {
        return Err(invalid());
    }
    Ok(*rect)
}

pub(super) fn capture(
    target: ExternalKeyboardTarget,
    current: KeyboardRunGuard,
    control: Arc<RunControl>,
    rect: ScreenRect,
) -> Arc<dyn ScreenCaptureBackend> {
    Arc::new(ScopedCapture {
        rect,
        current,
        control,
        allows: Box::new(move |r| target.allows_pointer_region(r.x, r.y, r.width, r.height)),
        #[cfg(windows)]
        source: Some(Box::new(
            crate::mkmacro::WindowsScreenCaptureBackend::bounded(),
        )),
        #[cfg(not(windows))]
        source: None,
    })
}

struct ScopedCapture {
    rect: ScreenRect,
    current: KeyboardRunGuard,
    control: Arc<RunControl>,
    allows: Box<dyn Fn(ScreenRect) -> bool + Send + Sync>,
    source: Option<Box<dyn ScreenCaptureBackend>>,
}

impl ScopedCapture {
    fn stopped(&self, cancelled: &dyn Fn() -> bool) -> bool {
        cancelled()
            || !self.control.is_active()
            || self.control.is_stopped()
            || self.control.is_paused()
    }

    fn check(&self, cancelled: &dyn Fn() -> bool) -> ExecResult {
        if self.stopped(cancelled) {
            return Err(cancelled_error());
        }
        let valid = (self.current)() && (self.allows)(self.rect) && (self.current)();
        if self.stopped(cancelled) {
            return Err(cancelled_error());
        }
        if !valid {
            return Err(invalid());
        }
        Ok(())
    }
}

impl ScreenCaptureBackend for ScopedCapture {
    fn virtual_desktop(&self) -> ExecResult<ScreenRect> {
        // The trait's default capture verifies containment against these
        // bounds. Do not expose or query any wider desktop geometry.
        checked_rect(&SearchRegion::Rectangle { rect: self.rect })
    }

    fn region_bounds(&self, region: &SearchRegion) -> ExecResult<ScreenRect> {
        let rect = checked_rect(region)?;
        if rect != self.rect {
            return Err(invalid());
        }
        Ok(rect)
    }

    fn capture_rect(
        &self,
        rect: ScreenRect,
        cancelled: &dyn Fn() -> bool,
    ) -> ExecResult<RgbaImage> {
        self.region_bounds(&SearchRegion::Rectangle { rect })?;
        if self.stopped(cancelled) {
            return Err(cancelled_error());
        }
        let source = self.source.as_ref().ok_or_else(|| {
            ExecutionDiagnostic::new(
                DiagnosticKind::UnsupportedOperation,
                "Bounded pointer capture requires Windows.",
            )
        })?;
        self.check(cancelled)?;
        let image = source.capture_rect(rect, &|| self.stopped(cancelled) || !(self.current)());
        let authority = self.check(cancelled);
        if matches!(&image, Err(error) if error.kind == DiagnosticKind::Cancelled) {
            return image;
        }
        authority?;
        let image = image?;
        if image.dimensions() != (rect.width, rect.height) {
            return Err(ExecutionDiagnostic::new(
                DiagnosticKind::Backend,
                "Pointer capture returned unexpected dimensions.",
            ));
        }
        Ok(image)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};

    struct Fake {
        calls: Arc<AtomicUsize>,
        after: Box<dyn Fn() + Send + Sync>,
    }

    impl ScreenCaptureBackend for Fake {
        fn virtual_desktop(&self) -> ExecResult<ScreenRect> {
            panic!("unexpected desktop query")
        }
        fn region_bounds(&self, _: &SearchRegion) -> ExecResult<ScreenRect> {
            panic!("unexpected region query")
        }
        fn capture_rect(
            &self,
            rect: ScreenRect,
            cancelled: &dyn Fn() -> bool,
        ) -> ExecResult<RgbaImage> {
            assert!(!cancelled());
            self.calls.fetch_add(1, SeqCst);
            (self.after)();
            Ok(RgbaImage::new(rect.width, rect.height))
        }
    }

    fn fixture(after: impl Fn() + Send + Sync + 'static) -> (ScopedCapture, Arc<AtomicUsize>) {
        let calls = Arc::new(AtomicUsize::new(0));
        let control = Arc::new(RunControl::default());
        control.reset();
        let rect = ScreenRect::new(-30, 8, 12, 6);
        (
            ScopedCapture {
                rect,
                current: Arc::new(|| true),
                control,
                allows: Box::new(move |r| r == rect),
                source: Some(Box::new(Fake {
                    calls: calls.clone(),
                    after: Box::new(after),
                })),
            },
            calls,
        )
    }

    #[test]
    fn fixed_geometry_checks_area_and_signed_endpoints() {
        let check = |rect| checked_rect(&SearchRegion::Rectangle { rect });
        assert!(check(ScreenRect::new(-128, 0, 128, 128)).is_ok());
        assert!(check(ScreenRect::new(0, 0, 129, 128)).is_err());
        assert!(check(ScreenRect::new(0, 0, 0, 1)).is_err());
        assert!(check(ScreenRect::new(i32::MAX, 0, 2, 1)).is_err());
        assert!(check(ScreenRect::new(0, 0, 65536, 65536)).is_err());
        assert!(checked_rect(&SearchRegion::Desktop).is_err());
    }

    #[test]
    fn only_exact_live_rectangle_reaches_source() {
        let (mut backend, calls) = fixture(|| {});
        let rect = backend.rect;
        assert!(backend.capture(&SearchRegion::Desktop, &|| false).is_err());
        assert!(
            backend
                .capture_rect(
                    ScreenRect {
                        x: rect.x + 1,
                        ..rect
                    },
                    &|| false
                )
                .is_err()
        );
        assert_eq!(
            backend.capture_rect(rect, &|| true).unwrap_err().kind,
            DiagnosticKind::Cancelled
        );
        assert_eq!(calls.load(SeqCst), 0);
        let result = backend
            .capture(&SearchRegion::Rectangle { rect }, &|| false)
            .unwrap();
        assert_eq!(result.origin, (rect.x, rect.y));
        backend.allows = Box::new(|_| false);
        assert!(backend.capture_rect(rect, &|| false).is_err());
        assert_eq!(calls.load(SeqCst), 1);
    }

    #[test]
    fn stale_owner_region_or_cancellation_discards_captured_pixels() {
        for mode in 0..3 {
            let live = Arc::new(AtomicBool::new(true));
            let retire = live.clone();
            let (mut backend, calls) = fixture(move || retire.store(false, SeqCst));
            let guard = live.clone();
            match mode {
                0 => backend.current = Arc::new(move || guard.load(SeqCst)),
                1 => backend.allows = Box::new(move |_| guard.load(SeqCst)),
                _ => {}
            }
            let failure = backend
                .capture_rect(backend.rect, &|| mode == 2 && !live.load(SeqCst))
                .unwrap_err();
            assert_eq!(
                failure.kind,
                if mode == 2 {
                    DiagnosticKind::Cancelled
                } else {
                    DiagnosticKind::InvalidTarget
                }
            );
            assert_eq!(calls.load(SeqCst), 1);
        }
    }
}
