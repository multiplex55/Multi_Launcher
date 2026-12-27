use chrono::Local;
use std::borrow::Cow;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::plugins::screenshot::screenshot_dir;
use screenshots::Screen;
use windows::Win32::Foundation::{BOOL, HWND, LPARAM, RECT};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GA_ROOTOWNER, GetAncestor, GetForegroundWindow, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible,
};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Window,
    Region,
    Desktop,
}

#[derive(Debug)]
pub enum ScreenshotCaptureError {
    RegionSelectionCancelled,
    RegionSelectionTimedOut,
    ExcludedForegroundWindow,
    UnexpectedForegroundWindow,
    ForeignWindowCoversCapture,
}

impl std::fmt::Display for ScreenshotCaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::RegionSelectionCancelled => {
                write!(f, "region capture cancelled by user")
            }
            Self::RegionSelectionTimedOut => {
                write!(f, "region capture timed out waiting for clipboard image")
            }
            Self::ExcludedForegroundWindow => {
                write!(
                    f,
                    "the foreground window belongs to the screenshot launcher"
                )
            }
            Self::UnexpectedForegroundWindow => {
                write!(
                    f,
                    "the foreground window does not match the owned capture target"
                )
            }
            Self::ForeignWindowCoversCapture => {
                write!(f, "a foreign window covers the requested screenshot target")
            }
        }
    }
}

impl std::error::Error for ScreenshotCaptureError {}

#[derive(Clone, Debug, PartialEq)]
pub struct ClipboardSnapshot {
    pub width: usize,
    pub height: usize,
    pub bytes: Vec<u8>,
}

const REGION_CAPTURE_TIMEOUT: Duration = Duration::from_secs(10);
const REGION_CAPTURE_POLL_INTERVAL: Duration = Duration::from_millis(100);

pub fn is_cancel_or_timeout(err: &anyhow::Error) -> bool {
    err.downcast_ref::<ScreenshotCaptureError>()
        .is_some_and(|inner| {
            matches!(
                inner,
                ScreenshotCaptureError::RegionSelectionCancelled
                    | ScreenshotCaptureError::RegionSelectionTimedOut
            )
        })
}

pub fn wait_for_new_clipboard_image<F>(
    get_image: F,
    old: Option<ClipboardSnapshot>,
    timeout: Duration,
    poll_interval: Duration,
) -> anyhow::Result<ClipboardSnapshot>
where
    F: FnMut() -> Option<ClipboardSnapshot>,
{
    wait_for_new_clipboard_image_with_cancel(get_image, old, timeout, poll_interval, || false)
}

pub fn wait_for_new_clipboard_image_with_cancel<F, C>(
    mut get_image: F,
    old: Option<ClipboardSnapshot>,
    timeout: Duration,
    poll_interval: Duration,
    mut is_cancelled: C,
) -> anyhow::Result<ClipboardSnapshot>
where
    F: FnMut() -> Option<ClipboardSnapshot>,
    C: FnMut() -> bool,
{
    let start = Instant::now();
    loop {
        if is_cancelled() {
            anyhow::bail!(ScreenshotCaptureError::RegionSelectionCancelled);
        }
        let current = get_image();
        if is_cancelled() {
            anyhow::bail!(ScreenshotCaptureError::RegionSelectionCancelled);
        }
        if let Some(cur) = current
            && old.as_ref() != Some(&cur)
        {
            return Ok(cur);
        }
        if start.elapsed() >= timeout {
            anyhow::bail!(ScreenshotCaptureError::RegionSelectionTimedOut);
        }
        std::thread::sleep(poll_interval);
    }
}

pub fn capture_raw(mode: Mode) -> anyhow::Result<image::RgbaImage> {
    capture_raw_excluding(mode, &[])
}

/// Use the native region picker and stop waiting when the owning request is cancelled.
pub fn capture_region_cancellable(cancelled: &AtomicBool) -> anyhow::Result<image::RgbaImage> {
    capture_raw_for_owned_target_cancellable(Mode::Region, &[], None, cancelled)
}

/// Capture the specified, currently foreground owned window after checking
/// that no foreign window covers it.
///
/// This narrow entry point is shared by frontends that need to bind a window
/// capture to the launcher window that initiated it. It always uses window
/// capture and cannot be used to authorize desktop or region captures.
#[cfg(windows)]
pub fn capture_active_window_for_owned_target(
    expected_process_id: u32,
    expected_hwnd: usize,
) -> anyhow::Result<image::RgbaImage> {
    capture_raw_for_owned_target(
        Mode::Window,
        &[],
        Some(WindowCaptureTarget {
            process_id: expected_process_id,
            hwnd: expected_hwnd,
        }),
    )
}

/// Capture using one foreground-window lookup and refuse a delayed target that
/// resolves to one of the launcher's own native windows.
pub(crate) fn capture_raw_excluding(
    mode: Mode,
    excluded_windows: &[usize],
) -> anyhow::Result<image::RgbaImage> {
    capture_raw_for_owned_target(mode, excluded_windows, None)
}

/// Capture through the same foreground lookup used to choose the window. The
/// optional expectation binds a checked capture to its intended foreground window.
pub(crate) fn capture_raw_for_owned_target(
    mode: Mode,
    excluded_windows: &[usize],
    expected_target: Option<WindowCaptureTarget>,
) -> anyhow::Result<image::RgbaImage> {
    capture_raw_for_owned_target_with_cancel(mode, excluded_windows, expected_target, None)
}

/// Capture through the owned worker while observing its cancellation signal
/// during a bounded region-clipboard wait.
pub(crate) fn capture_raw_for_owned_target_cancellable(
    mode: Mode,
    excluded_windows: &[usize],
    expected_target: Option<WindowCaptureTarget>,
    cancelled: &AtomicBool,
) -> anyhow::Result<image::RgbaImage> {
    capture_raw_for_owned_target_with_cancel(
        mode,
        excluded_windows,
        expected_target,
        Some(cancelled),
    )
}

fn capture_raw_for_owned_target_with_cancel(
    mode: Mode,
    excluded_windows: &[usize],
    expected_target: Option<WindowCaptureTarget>,
    cancelled: Option<&AtomicBool>,
) -> anyhow::Result<image::RgbaImage> {
    if expected_target.is_some() && mode != Mode::Window {
        anyhow::bail!(ScreenshotCaptureError::UnexpectedForegroundWindow);
    }
    match mode {
        Mode::Desktop => {
            let screen = Screen::from_point(0, 0)?;
            Ok(screen.capture()?)
        }
        Mode::Window => {
            let hwnd = unsafe { GetForegroundWindow() };
            if hwnd.is_invalid() {
                anyhow::bail!("invalid window");
            }
            if foreground_is_excluded(hwnd.0 as usize, excluded_windows) {
                anyhow::bail!(ScreenshotCaptureError::ExcludedForegroundWindow);
            }
            let mut rect = RECT::default();
            unsafe { GetWindowRect(hwnd, &mut rect) }?;
            if let Some(expected) = expected_target {
                let mut process_id = 0;
                let thread_id = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process_id)) };
                if thread_id == 0
                    || process_id == 0
                    || hwnd.0 as usize != expected.hwnd
                    || process_id != expected.process_id
                    || !unsafe { IsWindowVisible(hwnd) }.as_bool()
                    || unsafe { IsIconic(hwnd) }.as_bool()
                    || rect.right <= rect.left
                    || rect.bottom <= rect.top
                {
                    anyhow::bail!(ScreenshotCaptureError::UnexpectedForegroundWindow);
                }
                ensure_no_foreign_capture_coverage(hwnd, expected, rect)?;
            }
            let width = (rect.right - rect.left) as u32;
            let height = (rect.bottom - rect.top) as u32;
            let screen = Screen::from_point(rect.left + 1, rect.top + 1)?;
            Ok(screen.capture_area(
                rect.left - screen.display_info.x,
                rect.top - screen.display_info.y,
                width,
                height,
            )?)
        }
        Mode::Region => {
            use std::process::Command;

            // Wait for the snipping tool to provide a new clipboard image
            let mut cb = arboard::Clipboard::new()?;
            let old = cb.get_image().ok().map(|img| ClipboardSnapshot {
                width: img.width,
                height: img.height,
                bytes: img.bytes.into_owned(),
            });

            if cancelled.is_some_and(|signal| signal.load(Ordering::Acquire)) {
                anyhow::bail!(ScreenshotCaptureError::RegionSelectionCancelled);
            }
            Command::new("explorer")
                .arg("ms-screenclip:")
                .spawn()
                .map_err(|error| {
                    anyhow::anyhow!("could not launch Windows region selection: {error}")
                })?;

            let img = wait_for_new_clipboard_image_with_cancel(
                || {
                    cb.get_image().ok().map(|img| ClipboardSnapshot {
                        width: img.width,
                        height: img.height,
                        bytes: img.bytes.into_owned(),
                    })
                },
                old,
                REGION_CAPTURE_TIMEOUT,
                REGION_CAPTURE_POLL_INTERVAL,
                || cancelled.is_some_and(|signal| signal.load(Ordering::Acquire)),
            )?;

            let buf = image::RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes)
                .ok_or_else(|| anyhow::anyhow!("invalid clipboard image"))?;
            Ok(buf)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowCaptureTarget {
    pub process_id: u32,
    pub hwnd: usize,
}

#[cfg(windows)]
struct CaptureCoverageScan {
    target: HWND,
    target_process_id: u32,
    target_rect: RECT,
    target_seen: bool,
    obstruction: Option<CaptureObstruction>,
    query_failed: Option<usize>,
}

#[cfg(windows)]
struct CaptureObstruction {
    hwnd: HWND,
    process_id: u32,
    thread_id: u32,
    rect: RECT,
    // The coverage check only asks about ownership for same-process windows.
    root_owner: Option<HWND>,
}

#[cfg(windows)]
fn obstruction_kind(class: Option<&str>, launcher: bool) -> &'static str {
    match class {
        None => "unknown",
        Some("Shell_TrayWnd" | "Shell_SecondaryTrayWnd") => "taskbar",
        Some("tooltips_class32") => "tooltip",
        Some(_) if launcher => "launcher_sibling",
        Some(_) => "other",
    }
}

#[cfg(windows)]
fn coverage_overlap(rect: RECT, target: RECT) -> &'static str {
    if !rects_intersect(rect, target) || rect.left >= rect.right || rect.top >= rect.bottom {
        "unknown"
    } else if rect.left <= target.left
        && rect.top <= target.top
        && rect.right >= target.right
        && rect.bottom >= target.bottom
    {
        "total"
    } else {
        "partial"
    }
}

#[cfg(windows)]
impl CaptureObstruction {
    fn trace(&self, scan: &CaptureCoverageScan) {
        use windows::Win32::Foundation::{GetLastError, SetLastError, WIN32_ERROR};
        use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
        use windows::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetClassNameW, GetWindowLongW, WS_EX_LAYERED, WS_EX_TOPMOST,
        };

        // Diagnostics cannot affect admission. Keep native identifiers and class
        // text local and discard enrichment if the sampled window has changed.
        // The HWND is a borrowed OS identifier. All output buffers remain live
        // for the synchronous calls and DWM receives the size of its u32 output.
        let mut buffer = [0u16; 257];
        let mut cloaked = 0u32;
        let mut rect = RECT::default();
        let mut pid = 0;
        let (length, style, cloak, current) = unsafe {
            let length = GetClassNameW(self.hwnd, &mut buffer);
            SetLastError(WIN32_ERROR(0));
            let style = GetWindowLongW(self.hwnd, GWL_EXSTYLE) as u32;
            let style = (style != 0 || GetLastError() == WIN32_ERROR(0)).then_some(style);
            let cloak = DwmGetWindowAttribute(
                self.hwnd,
                DWMWA_CLOAKED,
                (&mut cloaked as *mut u32).cast(),
                std::mem::size_of::<u32>() as u32,
            )
            .is_ok()
            .then_some(cloaked != 0);
            let current = IsWindowVisible(self.hwnd).as_bool()
                && GetWindowRect(self.hwnd, &mut rect).is_ok()
                && rect == self.rect
                && self
                    .root_owner
                    .is_none_or(|owner| GetAncestor(self.hwnd, GA_ROOTOWNER) == owner)
                && GetWindowThreadProcessId(self.hwnd, Some(&mut pid)) == self.thread_id
                && pid == self.process_id;
            (length, style, cloak, current)
        };
        let class = (current && length > 0 && (length as usize) < buffer.len() - 1)
            .then(|| String::from_utf16(&buffer[..length as usize]).ok())
            .flatten();
        let style = style.filter(|_| current);
        let same_process = self.process_id == scan.target_process_id;
        let owned = self
            .root_owner
            .filter(|owner| current && !owner.is_invalid())
            .map(|owner| owner == scan.target);
        tracing::debug!(
            target: "multi_launcher::screenshot",
            category = obstruction_kind(class.as_deref(), self.process_id == std::process::id()),
            same_process,
            observation_current = current,
            owned_by_target = ?owned,
            overlap = coverage_overlap(self.rect, scan.target_rect),
            cloaked = ?cloak.filter(|_| current),
            topmost = ?style.map(|bits| bits & WS_EX_TOPMOST.0 != 0),
            layered = ?style.map(|bits| bits & WS_EX_LAYERED.0 != 0),
            "screenshot target coverage refused"
        );
    }
}

#[cfg(windows)]
unsafe extern "system" fn inspect_capture_coverage(hwnd: HWND, parameter: LPARAM) -> BOOL {
    let scan = unsafe { &mut *(parameter.0 as *mut CaptureCoverageScan) };
    if hwnd == scan.target {
        scan.target_seen = true;
        return BOOL(0);
    }
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return BOOL(1);
    }
    let mut rect = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut rect) }.is_err() {
        scan.query_failed = Some(hwnd.0 as usize);
        return BOOL(0);
    }
    if !rects_intersect(rect, scan.target_rect) {
        return BOOL(1);
    }
    let mut process_id = 0;
    let thread_id = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process_id)) };
    if thread_id == 0 || process_id == 0 {
        scan.query_failed = Some(hwnd.0 as usize);
        return BOOL(0);
    }
    // Same-process popup windows owned by the selected application window
    // (menus and tooltips) are part of its surface. Any other intersecting
    // window above it makes the sampled pixels ambiguous and is refused.
    let root_owner =
        (process_id == scan.target_process_id).then(|| unsafe { GetAncestor(hwnd, GA_ROOTOWNER) });
    if root_owner == Some(scan.target) {
        BOOL(1)
    } else {
        scan.obstruction = Some(CaptureObstruction {
            hwnd,
            process_id,
            thread_id,
            rect,
            root_owner,
        });
        BOOL(0)
    }
}

#[cfg(windows)]
fn ensure_no_foreign_capture_coverage(
    target: HWND,
    expected: WindowCaptureTarget,
    target_rect: RECT,
) -> anyhow::Result<()> {
    let mut scan = CaptureCoverageScan {
        target,
        target_process_id: expected.process_id,
        target_rect,
        target_seen: false,
        obstruction: None,
        query_failed: None,
    };
    let enumeration = unsafe {
        EnumWindows(
            Some(inspect_capture_coverage),
            LPARAM((&mut scan as *mut CaptureCoverageScan) as isize),
        )
    };
    finish_coverage_scan(&scan, enumeration)
}

#[cfg(windows)]
fn finish_coverage_scan(
    scan: &CaptureCoverageScan,
    enumeration: windows::core::Result<()>,
) -> anyhow::Result<()> {
    if let Some(hwnd) = scan.query_failed {
        anyhow::bail!("could not verify coverage above the screenshot target (HWND 0x{hwnd:x})");
    }
    // The callback intentionally stops enumeration when it finds an obstruction.
    if let Some(obstruction) = &scan.obstruction {
        if tracing::enabled!(target: "multi_launcher::screenshot", tracing::Level::DEBUG) {
            obstruction.trace(scan);
        }
        anyhow::bail!(ScreenshotCaptureError::ForeignWindowCoversCapture);
    }
    if !scan.target_seen {
        if let Err(error) = enumeration {
            anyhow::bail!("could not enumerate windows above the screenshot target: {error}");
        }
        anyhow::bail!(ScreenshotCaptureError::UnexpectedForegroundWindow);
    }
    Ok(())
}

fn rects_intersect(a: RECT, b: RECT) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}

fn foreground_is_excluded(hwnd: usize, excluded_windows: &[usize]) -> bool {
    excluded_windows.contains(&hwnd)
}

#[cfg(test)]
mod delayed_capture_tests {
    use super::{
        Mode, ScreenshotCaptureError, WindowCaptureTarget, capture_raw_for_owned_target,
        foreground_is_excluded,
    };

    #[cfg(windows)]
    #[test]
    fn screenshot_coverage_categories_never_return_native_class_text() {
        use super::obstruction_kind;

        assert_eq!(obstruction_kind(None, true), "unknown");
        assert_eq!(obstruction_kind(Some("Shell_TrayWnd"), false), "taskbar");
        assert_eq!(
            obstruction_kind(Some("Shell_SecondaryTrayWnd"), false),
            "taskbar"
        );
        assert_eq!(obstruction_kind(Some("tooltips_class32"), true), "tooltip");
        assert_eq!(obstruction_kind(Some("unlisted"), true), "launcher_sibling");
        assert_eq!(obstruction_kind(Some("unlisted"), false), "other");
    }

    #[cfg(windows)]
    #[test]
    fn screenshot_coverage_edges_do_not_intersect_and_partial_is_not_total() {
        use super::{RECT, coverage_overlap, rects_intersect};

        let target = RECT {
            left: -40,
            top: 2,
            right: 20,
            bottom: 35,
        };
        for edge in [
            RECT {
                left: 20,
                right: 40,
                ..target
            },
            RECT {
                top: 35,
                bottom: 45,
                ..target
            },
        ] {
            assert!(!rects_intersect(edge, target));
            assert_eq!(coverage_overlap(edge, target), "unknown");
        }
        assert_eq!(coverage_overlap(target, target), "total");
        assert_eq!(
            coverage_overlap(
                RECT {
                    left: -45,
                    ..target
                },
                target
            ),
            "total"
        );
        assert_eq!(
            coverage_overlap(RECT { left: 19, ..target }, target),
            "partial"
        );
        assert_eq!(
            coverage_overlap(
                RECT {
                    left: 0,
                    right: 0,
                    ..target
                },
                target
            ),
            "unknown"
        );
    }

    #[cfg(windows)]
    #[test]
    fn screenshot_coverage_unavailable_metadata_still_refuses_the_capture() {
        use super::{CaptureCoverageScan, CaptureObstruction, HWND, RECT, finish_coverage_scan};
        use std::sync::{Arc, Mutex};

        #[derive(Clone, Default)]
        struct Log(Arc<Mutex<Vec<u8>>>);
        impl std::io::Write for Log {
            fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                self.0.lock().unwrap().extend_from_slice(bytes);
                Ok(bytes.len())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }

        let rect = RECT {
            left: 0,
            top: 0,
            right: 40,
            bottom: 60,
        };
        let scan = CaptureCoverageScan {
            target: HWND::default(),
            target_process_id: 1,
            target_rect: rect,
            target_seen: false,
            query_failed: None,
            obstruction: Some(CaptureObstruction {
                hwnd: HWND::default(),
                process_id: 2,
                thread_id: 3,
                rect,
                root_owner: None,
            }),
        };
        for level in [tracing::Level::INFO, tracing::Level::DEBUG] {
            let log = Log::default();
            let writer = log.clone();
            let subscriber = tracing_subscriber::fmt()
                .without_time()
                .with_ansi(false)
                .with_target(false)
                .with_level(false)
                .with_max_level(level)
                .with_writer(move || writer.clone())
                .finish();
            let error = tracing::subscriber::with_default(subscriber, || {
                finish_coverage_scan(&scan, Ok(())).unwrap_err()
            });
            assert!(matches!(
                error.downcast_ref::<ScreenshotCaptureError>(),
                Some(ScreenshotCaptureError::ForeignWindowCoversCapture)
            ));
            assert_eq!(
                error.to_string(),
                "a foreign window covers the requested screenshot target"
            );
            let output = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
            if level == tracing::Level::INFO {
                assert!(output.is_empty());
                continue;
            }
            assert_eq!(output.lines().count(), 1);
            // An exact allowlist catches additional fields, including native
            // identifiers, class text, coordinates, paths and window titles.
            let fields = output
                .trim()
                .strip_prefix("screenshot target coverage refused")
                .unwrap();
            let mut actual: Vec<_> = fields.split_whitespace().collect();
            actual.sort_unstable();
            assert_eq!(
                actual,
                [
                    "category=\"unknown\"",
                    "cloaked=None",
                    "layered=None",
                    "observation_current=false",
                    "overlap=\"total\"",
                    "owned_by_target=None",
                    "same_process=false",
                    "topmost=None",
                ]
            );
        }
    }

    #[test]
    fn screenshot_countdown_window_target_exclusion_is_exact() {
        let excluded = [0x10usize, 0x20];
        assert!(foreground_is_excluded(0x10, &excluded));
        assert!(foreground_is_excluded(0x20, &excluded));
        assert!(!foreground_is_excluded(0x21, &excluded));
        assert!(!foreground_is_excluded(0x10, &[]));
    }

    #[test]
    fn screenshot_countdown_owned_target_refuses_non_window_acquisition_before_side_effects() {
        let expected = WindowCaptureTarget {
            process_id: 1234,
            hwnd: 0x4567,
        };
        for mode in [Mode::Region, Mode::Desktop] {
            let error = capture_raw_for_owned_target(mode, &[], Some(expected))
                .expect_err("an explicitly owned QA target authorizes only Window capture");
            assert!(matches!(
                error.downcast_ref::<ScreenshotCaptureError>(),
                Some(ScreenshotCaptureError::UnexpectedForegroundWindow)
            ));
        }
    }
}

pub fn capture(mode: Mode, clipboard: bool) -> anyhow::Result<PathBuf> {
    let dir = screenshot_dir();
    std::fs::create_dir_all(&dir)?;
    let filename = format!(
        "multi_launcher_{}.png",
        Local::now().format("%Y%m%d_%H%M%S")
    );
    let path = dir.join(filename);
    let img = capture_raw(mode)?;
    img.save(&path)?;
    if clipboard {
        let (w, h) = img.dimensions();
        let mut cb = arboard::Clipboard::new()?;
        cb.set_image(arboard::ImageData {
            width: w as usize,
            height: h as usize,
            bytes: Cow::Owned(img.into_raw()),
        })?;
    } else {
        open::that(&path)?;
    }
    Ok(path)
}
