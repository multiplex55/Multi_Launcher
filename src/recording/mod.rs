mod controller;
mod gif;
mod model;
#[cfg(windows)]
mod mp4_windows;
mod output;
mod session;
mod stop_hotkey;
mod windows;

pub use controller::{
    RecordingController, RecordingControllerOutcome, RecordingControllerSnapshot,
    RecordingWriterPreparation,
};
pub(crate) use gif::GifRecording;
pub use model::{
    CanvasSize, CaptureIdentity, CaptureTarget, FrameError, FrameRate, FrameStamp, FrameTimeline,
    MAX_CANVAS_HEIGHT, MAX_CANVAS_WIDTH, MAX_DISPLAY_DEVICE_NAME_BYTES, MAX_FRAME_BYTES,
    MAX_FRAMES_PER_SECOND, MAX_RECORDING_SECONDS, MIN_FRAMES_PER_SECOND, OutputScale,
    RecorderState, RecordingDurationLimit, RecordingEndReason, RecordingFailure, RecordingFormat, RecordingOptions,
    RecordingRequest, RecordingSummary, RequestError, RgbaFrame, TimedFrame,
};
#[cfg(windows)]
pub(crate) use mp4_windows::Mp4Recording;
pub use session::{
    CapturePoll, CaptureSource, CaptureStopToken, CaptureTerminal, ConsumerFrame,
    FinalizationPermit, RecorderClock, RecordingBackend, RecordingSession, RecordingSessionError,
    RecordingSessionView, SinkReceipt, SystemRecorderClock,
};
pub use stop_hotkey::RecordingStopHotkeyBridge;
pub use windows::WindowsRecordingBackend;
pub use windows::{RecordingDisplayTarget, enumerate_recording_displays};
pub(crate) use windows::{describe_recording_window, validate_recording_target};

/// Freeze one display and an optional physical region before choosing output.
pub fn freeze_display_recording_request(
    target: &CaptureTarget,
    region: Option<crate::mkmacro::ScreenRect>,
    options: RecordingOptions,
    scale: OutputScale,
) -> Result<RecordingRequest, String> {
    if !matches!(target.identity(), CaptureIdentity::Display { .. }) {
        return Err("The recording target is not a display.".into());
    }
    validate_recording_target(target)?;
    RecordingRequest::new_with_scale(target.clone(), region.unwrap_or(target.target_bounds()), options, scale)
        .map_err(|error| error.to_string())
}

/// Recheck the same display identity and bounds after the output chooser.
pub fn revalidate_display_recording_request(request: &RecordingRequest) -> Result<(), String> {
    if !matches!(request.target().identity(), CaptureIdentity::Display { .. }) {
        return Err("The recording target is not a display.".into());
    }
    validate_recording_target(request.target())
}

/// Freeze the selected catalog window and its physical bounds before choosing
/// an output path. This only describes the target and never starts capture.
pub fn freeze_window_recording_request(
    catalog: &crate::window_catalog::WindowCatalog,
    hwnd: usize,
    pid: u32,
    options: RecordingOptions,
    scale: OutputScale,
) -> Result<RecordingRequest, String> {
    if !catalog
        .snapshot()
        .iter()
        .any(|window| window.hwnd == hwnd && window.pid == pid)
        || !catalog
            .describe_current(hwnd)
            .is_some_and(|window| window.pid == pid)
    {
        return Err("the selected window is no longer available".into());
    }
    let target = describe_recording_window(hwnd, pid)?;
    let region = target.target_bounds();
    RecordingRequest::new_with_scale(target, region, options, scale)
        .map_err(|error| error.to_string())
}

/// Recheck the frozen window identity and bounds after the output chooser.
/// Pass the same request to the controller only after this succeeds.
pub fn revalidate_window_recording_request(request: &RecordingRequest) -> Result<(), String> {
    if !matches!(request.target().identity(), CaptureIdentity::Window { .. }) {
        return Err("the recording request does not identify a window".into());
    }
    validate_recording_target(request.target())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window_catalog::{WindowCatalog, WindowDescriptor};

    #[test]
    fn window_recording_freeze_rejects_missing_or_reused_catalog_window() {
        let selected = WindowDescriptor {
            title: "Recorder fixture".into(),
            hwnd: 10,
            pid: 20,
            executable: None,
            process_path: None,
            class_name: None,
        };
        let missing = WindowCatalog::from_snapshot_with_descriptor(Vec::new(), |_| {
            panic!("an absent catalog row must not reach the live lookup")
        });
        let mut replacement = selected.clone();
        replacement.pid = 21;
        let replaced = WindowCatalog::from_snapshot_with_descriptor(vec![selected], move |_| {
            Some(replacement.clone())
        });
        for catalog in [missing, replaced] {
            let error = freeze_window_recording_request(
                &catalog,
                10,
                20,
                RecordingOptions::defaults_for(RecordingFormat::Gif),
                OutputScale::Fit,
            )
            .unwrap_err();
            assert_eq!(error, "the selected window is no longer available");
        }
    }
}
