//! Shared native rectangle selection and source capture for Image Crop.

use super::mkmacro_dialog::{
    visual_capture_workflow::SharedVisualOverlayController,
    visual_overlay::{OperationId, RectanglePurpose, VisualOverlayEvent},
};
use crate::mkmacro::{ScreenCaptureBackend, ScreenRect, WindowsScreenCaptureBackend};
use image::RgbaImage;
use std::sync::Arc;

#[derive(Default)]
pub struct CropScreenshotPicker {
    overlay: Option<SharedVisualOverlayController>,
}

impl CropScreenshotPicker {
    pub fn begin(&mut self) -> Result<CropScreenshotSelection, String> {
        let overlay = self
            .overlay
            .get_or_insert_with(SharedVisualOverlayController::new_crop_owner);
        let backend: Arc<dyn ScreenCaptureBackend> =
            Arc::new(WindowsScreenCaptureBackend::system());
        let operation = begin_selection(overlay, backend.as_ref())?;
        Ok(CropScreenshotSelection {
            overlay: overlay.clone(),
            backend,
            operation: Some(operation),
        })
    }
}

pub struct CropScreenshotSelection {
    overlay: SharedVisualOverlayController,
    backend: Arc<dyn ScreenCaptureBackend>,
    operation: Option<OperationId>,
}

impl CropScreenshotSelection {
    /// Requests cancellation. Poll until the native owner acknowledges cleanup.
    pub fn cancel(&self) {
        if let Some(operation) = self.operation {
            self.overlay.cancel_operation(operation);
        }
    }

    /// Yields a capture only after the exact native rectangle operation ends.
    pub fn poll(&mut self) -> Option<Result<Option<CropScreenshotRegion>, String>> {
        let operation = self.operation?;
        let event = self.overlay.poll_rectangle_event(operation)?;
        self.operation = None;
        Some(selected_rect(operation, event).map(|rect| {
            rect.map(|rect| CropScreenshotRegion {
                rect,
                backend: Arc::clone(&self.backend),
            })
        }))
    }
}

impl Drop for CropScreenshotSelection {
    fn drop(&mut self) {
        self.cancel();
    }
}

pub struct CropScreenshotRegion {
    rect: ScreenRect,
    backend: Arc<dyn ScreenCaptureBackend>,
}

impl CropScreenshotRegion {
    pub fn capture(self, cancelled: &dyn Fn() -> bool) -> Result<RgbaImage, String> {
        capture_rect(self.backend.as_ref(), self.rect, cancelled)
    }
}

pub(super) fn begin_selection(
    overlay: &SharedVisualOverlayController,
    backend: &dyn ScreenCaptureBackend,
) -> Result<OperationId, String> {
    let desktop = backend
        .virtual_desktop()
        .map_err(|error| error.to_string())?;
    Ok(overlay.begin_rectangle_pick(RectanglePurpose::CropScreenshot, desktop))
}

pub(super) fn selected_rect(
    expected: OperationId,
    event: VisualOverlayEvent,
) -> Result<Option<ScreenRect>, String> {
    match event {
        VisualOverlayEvent::RectangleConfirmed {
            operation_id,
            purpose: RectanglePurpose::CropScreenshot,
            rect,
        } if operation_id == expected => Ok(Some(rect)),
        VisualOverlayEvent::Error {
            operation_id,
            error,
        } if operation_id == expected => Err(error.to_string()),
        _ => Ok(None),
    }
}

pub(super) fn capture_rect(
    backend: &dyn ScreenCaptureBackend,
    rect: ScreenRect,
    cancelled: &dyn Fn() -> bool,
) -> Result<RgbaImage, String> {
    if cancelled() {
        return Err("Screenshot crop was cancelled".into());
    }
    rect.validate_capture().map_err(|error| error.to_string())?;
    let pixels = backend
        .capture_rect(rect, cancelled)
        .map_err(|error| error.to_string())?;
    if cancelled() {
        return Err("Screenshot crop was cancelled".into());
    }
    if pixels.dimensions() != (rect.width, rect.height) {
        return Err("Screenshot capture did not match the selected region".into());
    }
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mkmacro::{ExecResult, SearchRegion};
    use std::sync::Mutex;

    #[derive(Default)]
    struct Capture(Mutex<Vec<ScreenRect>>);

    impl ScreenCaptureBackend for Capture {
        fn virtual_desktop(&self) -> ExecResult<ScreenRect> {
            Ok(ScreenRect::new(-400, -100, 800, 500))
        }

        fn region_bounds(&self, _: &SearchRegion) -> ExecResult<ScreenRect> {
            unreachable!("crop uses the exact selected desktop rectangle")
        }

        fn capture_rect(&self, rect: ScreenRect, _: &dyn Fn() -> bool) -> ExecResult<RgbaImage> {
            self.0.lock().unwrap().push(rect);
            Ok(RgbaImage::from_pixel(
                rect.width,
                rect.height,
                image::Rgba([80, 45, 20, 255]),
            ))
        }
    }

    #[test]
    fn screenshot_crop_captures_only_the_confirmed_signed_rectangle() {
        let rect = ScreenRect::new(-117, -24, 43, 32);
        let confirmation = |operation_id, purpose| VisualOverlayEvent::RectangleConfirmed {
            operation_id,
            purpose,
            rect,
        };
        let backend = Capture::default();
        assert_eq!(
            selected_rect(2, confirmation(1, RectanglePurpose::CropScreenshot)).unwrap(),
            None
        );
        assert_eq!(
            selected_rect(2, confirmation(2, RectanglePurpose::ScreenDrawExport)).unwrap(),
            None
        );
        assert_eq!(
            selected_rect(2, VisualOverlayEvent::Cancelled { operation_id: 2 }).unwrap(),
            None
        );
        assert!(capture_rect(&backend, rect, &|| true).is_err());
        assert!(backend.0.lock().unwrap().is_empty());

        let accepted = selected_rect(2, confirmation(2, RectanglePurpose::CropScreenshot))
            .unwrap()
            .unwrap();
        let pixels = capture_rect(&backend, accepted, &|| false).unwrap();
        assert_eq!(&*backend.0.lock().unwrap(), &[rect]);
        assert_eq!(pixels.dimensions(), (43, 32));
        assert_eq!(pixels.get_pixel(42, 31).0, [80, 45, 20, 255]);
    }
}
