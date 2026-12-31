//! One launcher-owned capture selection and its independently closable pin windows.

use super::pinboard_capture::{Exclusion, Mount, PinMount};
use super::*;
use gpui_kit::base::slider::SliderScale;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState, SliderValue};
use multi_launcher::{
    activity::ActivityCenter,
    gui::mkmacro_dialog::visual_capture_workflow::PinboardSelection,
    hotkey::launcher_invocation::{ExclusiveOwner, exclusive_owners},
    mkmacro::{ScreenCaptureBackend, ScreenRect},
    pinboard::{
        LivePinAttempt, Pin, PinCaptureIdentity, PinId, Pinboard, capture::CaptureCancellation, live::PinLiveStatus,
    },
    settings::SavedWindowPosition,
};
use std::collections::BTreeMap;

pub(super) const WAIT: &str = "Finish or cancel the screenshot pin capture before continuing.";
const SELECTOR_POLL: Duration = Duration::from_millis(25);
const RESTORE_RETRY: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(super) struct Host {
    session: Option<Session>,
    windows: BTreeMap<PinId, PinWindow>,
}

struct PinWindow {
    mount: PinMount,
    window: AnyWindowHandle,
    view: Entity<PinView>,
    _closed: Subscription,
    native_controls: Option<NativeControls>,
    last_confirmed_opacity: u8,
    native_error: Option<String>,
    layer: PinLayer,
    active: Arc<std::sync::atomic::AtomicBool>,
    live_wake: Option<Arc<HashWakeSignal>>,
}

pub(super) struct ListRow {
    pub mount: PinMount,
    pub dimensions: (u32, u32),
    pub preview: Option<Arc<RenderImage>>,
    pub controls: NativeControls,
    pub confirmed: bool,
    pub opacity_status: String,
    pub controls_available: bool,
    pub live_status: Option<PinLiveStatus>,
    pub live_available: bool,
}

pub(super) fn list_live_status_label(status: &PinLiveStatus) -> String {
    match status {
        PinLiveStatus::Live => "Live".into(),
        PinLiveStatus::Paused => "Paused".into(),
        PinLiveStatus::TemporarilyUnavailable(reason) => format!("Temporarily unavailable · {reason}"),
        PinLiveStatus::SourceClosed => "Source closed · frozen frame".into(),
        PinLiveStatus::Cancelled => "Capture cancelled · frozen frame".into(),
        PinLiveStatus::Error(error) => format!("Error · {error}"),
    }
}

pub(super) fn list_live_toggle_label(status: &PinLiveStatus) -> &'static str {
    if matches!(status, PinLiveStatus::Paused) { "Resume" } else { "Pause" }
}

pub(super) fn list_live_toggle_available(status: &PinLiveStatus) -> bool {
    !matches!(status, PinLiveStatus::SourceClosed | PinLiveStatus::Cancelled | PinLiveStatus::Error(_))
}

fn list_live_action(rendered: &PinLiveStatus, current: &PinLiveStatus) -> Option<Control> {
    if rendered != current || !list_live_toggle_available(current) { return None; }
    Some(if matches!(current, PinLiveStatus::Paused) { Control::ResumeLive } else { Control::PauseLive })
}

fn admitted_list_live_action(list_current: bool, pin_current: bool, current_mount: PinMount,
    rendered_mount: PinMount, rendered: &PinLiveStatus, current: &PinLiveStatus) -> Option<Control> {
    (list_current && pin_current && current_mount == rendered_mount)
        .then(|| list_live_action(rendered, current)).flatten()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct NativeControls {
    pub(super) topmost: bool,
    pub(super) click_through: bool,
    pub(super) opacity: u8,
}

pub(super) const RECOVERY_HINT: &str = "Use Recover in Screenshot Pins to turn off Click-Through.";

fn opacity_status(requested: u8, confirmed: Option<u8>, last: u8, error: Option<&str>) -> String {
    let mut status = match confirmed {
        Some(current) if current == requested => format!("Opacity applied: {requested}%"),
        Some(current) => format!("Opacity requested: {requested}% · current native value: {current}%"),
        None => format!("Opacity requested: {requested}% · awaiting native confirmation"),
    };
    if let Some(error) = error { status.push_str(&format!(" · status: {error}")); }
    if confirmed != Some(last) { status.push_str(&format!(" · last successful: {last}%")); }
    status
}

impl NativeControls {
    fn from_pin(pin: &multi_launcher::pinboard::Pin) -> Self {
        Self {
            topmost: pin.always_on_top(),
            click_through: pin.click_through(),
            opacity: pin.opacity_percent(),
        }
    }

    fn changed(mut self, action: Control) -> Self {
        match action {
            Control::Topmost => self.topmost = !self.topmost,
            Control::ClickThrough => self.click_through = !self.click_through,
            Control::Recover => self.click_through = false,
            Control::Opacity(delta) => self.opacity = next_opacity(self.opacity, delta),
            Control::SetOpacity(value) => self.opacity = value.clamp(
                multi_launcher::pinboard::MIN_PIN_OPACITY_PERCENT,
                multi_launcher::pinboard::MAX_PIN_OPACITY_PERCENT,
            ),
            Control::ResetOpacity => self.opacity = 100,
            _ => {}
        }
        self
    }
}

fn acknowledge_native(
    confirmed: &mut Option<NativeControls>,
    desired: NativeControls,
    result: Result<(), String>,
) -> Result<(), String> {
    *confirmed = result.as_ref().ok().map(|_| desired);
    result
}

#[derive(Clone, Copy, PartialEq)]
enum Control {
    Fit,
    Actual,
    Custom,
    Zoom(i16),
    SetZoom(f32),
    Topmost,
    ClickThrough,
    Recover,
    Opacity(i16),
    SetOpacity(u8),
    ResetOpacity,
    Copy,
    Save,
    PauseLive,
    ResumeLive,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PinScaleMode {
    Fit,
    Actual,
    Custom,
}

struct PinView {
    owner: WeakEntity<RootWindow>,
    dimensions: (u32, u32),
    mode: PinScaleMode,
    zoom: f32,
    zoom_slider: Entity<SliderState>,
    opacity_slider: Entity<SliderState>,
    _slider_subscriptions: [Subscription; 2],
    controls: NativeControls,
    native_confirmed: bool,
    image: Option<Arc<RenderImage>>,
    mount: Option<PinMount>,
    live_status: Option<multi_launcher::pinboard::live::PinLiveStatus>,
}

impl PinView {
    fn new(owner: WeakEntity<RootWindow>, dimensions: (u32, u32), live_status: Option<PinLiveStatus>,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let zoom_slider = cx.new(|_| SliderState::new().min(MIN_PIN_ZOOM).max(MAX_PIN_ZOOM)
            .step(0.01).scale(SliderScale::Logarithmic).default_value(1.0));
        let opacity_slider = cx.new(|_| SliderState::new()
            .min(f32::from(multi_launcher::pinboard::MIN_PIN_OPACITY_PERCENT))
            .max(f32::from(multi_launcher::pinboard::MAX_PIN_OPACITY_PERCENT))
            .step(1.0).default_value(100.0));
        let zoom_subscription = cx.subscribe_in(&zoom_slider, window,
            |view, state, event: &SliderEvent, window, cx| {
                let SliderEvent::Change(SliderValue::Single(value)) = event else { return; };
                if view.zoom_slider != *state || view.mode != PinScaleMode::Custom { return; }
                if let Some(value) = valid_pin_zoom(*value) {
                    if view.zoom != value { view.control(Control::SetZoom(value), window, cx); }
                }
                cx.notify();
            });
        let opacity_subscription = cx.subscribe_in(&opacity_slider, window,
            |view, state, event: &SliderEvent, window, cx| {
                let SliderEvent::Change(SliderValue::Single(value)) = event else { return; };
                if view.opacity_slider != *state { return; }
                if let Some(value) = valid_pin_opacity(*value) {
                    if view.controls.opacity != value || !view.native_confirmed {
                        view.control(Control::SetOpacity(value), window, cx);
                    }
                }
                cx.notify();
            });
        Self {
            owner, dimensions, mode: PinScaleMode::Fit, zoom: 1.0,
            zoom_slider, opacity_slider, _slider_subscriptions: [zoom_subscription, opacity_subscription],
            controls: NativeControls { topmost: true, click_through: false, opacity: 100 },
            native_confirmed: true, image: None, mount: None, live_status,
        }
    }

    fn control(&mut self, action: Control, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mount) = self.mount else { return };
        if window.window_handle().window_id() != mount.mount.0
            || checked_native_window(window).ok().flatten() != Some(mount.mount.1)
        {
            return;
        }
        let action = match action {
            Control::Zoom(delta) => {
                let base = if self.mode == PinScaleMode::Custom { self.zoom } else { 1.0 };
                Control::SetZoom(next_zoom(base, delta))
            }
            Control::SetZoom(value) if self.mode != PinScaleMode::Custom || valid_pin_zoom(value).is_none() => return,
            other => other,
        };
        if let Ok(Some((controls, confirmed))) = self.owner.update(cx, |root, cx| {
            root.apply_pin_control(mount, action, None, Some(window), cx)
        }) {
            self.controls = controls;
            self.native_confirmed = confirmed;
            match action {
                Control::Fit => self.mode = PinScaleMode::Fit,
                Control::Actual => self.mode = PinScaleMode::Actual,
                Control::Custom => self.mode = PinScaleMode::Custom,
                Control::SetZoom(value) => {
                    self.mode = PinScaleMode::Custom;
                    self.zoom = value;
                }
                _ => {}
            }
            cx.notify();
        }
    }
}

impl Render for PinView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.zoom_slider.read(cx).value() != SliderValue::Single(self.zoom) {
            self.zoom_slider.update(cx, |slider, cx| slider.set_value(self.zoom, window, cx));
        }
        let opacity = f32::from(self.controls.opacity);
        if self.opacity_slider.read(cx).value() != SliderValue::Single(opacity) {
            self.opacity_slider.update(cx, |slider, cx| slider.set_value(opacity, window, cx));
        }
        let button =
            |name: &'static str, label: &'static str, action: Control, cx: &mut Context<Self>| {
                Button::new(name)
                    .label(label)
                    .on_click(cx.listener(move |view, _, window, cx| {
                        view.control(action, window, cx);
                    }))
            };
        let controls = self.controls;
        let toolbar = div()
            .flex()
            .flex_wrap()
            .gap_1()
            .p_1()
            .child(button("pin-fit", if self.mode == PinScaleMode::Fit { "Fit ✓" } else { "Fit" }, Control::Fit, cx))
            .child(button("pin-actual", if self.mode == PinScaleMode::Actual { "1:1 ✓" } else { "1:1" }, Control::Actual, cx))
            .child(button("pin-custom", if self.mode == PinScaleMode::Custom { "Custom ✓" } else { "Custom" }, Control::Custom, cx))
            .children((self.mode == PinScaleMode::Custom).then(|| div().flex().items_center().gap_1()
                .child(format!("Zoom {:.0}%", self.zoom * 100.0))
                .child(Slider::new(&self.zoom_slider).accessibility_label("Pin zoom")
                    .disabled(self.mount.is_none()).w(px(150.)).h(px(24.)))))
            .child(button("pin-zoom-out", "Zoom −", Control::Zoom(-10), cx))
            .child(button("pin-zoom-in", "Zoom +", Control::Zoom(10), cx))
            .child(button("pin-copy", "Copy Image", Control::Copy, cx))
            .child(button("pin-save", "Save As", Control::Save, cx))
            .children(self.live_status.as_ref().map(|status| match status {
                multi_launcher::pinboard::live::PinLiveStatus::Live => "Live".to_owned(),
                multi_launcher::pinboard::live::PinLiveStatus::Paused => "Paused".to_owned(),
                multi_launcher::pinboard::live::PinLiveStatus::TemporarilyUnavailable(reason) => {
                    format!("Temporarily unavailable: {reason}")
                }
                multi_launcher::pinboard::live::PinLiveStatus::SourceClosed => {
                    "Source closed".to_owned()
                }
                multi_launcher::pinboard::live::PinLiveStatus::Cancelled => {
                    "Capture cancelled · frozen frame".to_owned()
                }
                multi_launcher::pinboard::live::PinLiveStatus::Error(reason) => {
                    format!("Capture error: {reason}")
                }
            }))
            .children(self.live_status.as_ref().map(|status| {
                button("pin-live-pause", "Pause", Control::PauseLive, cx).disabled(matches!(
                    status,
                    multi_launcher::pinboard::live::PinLiveStatus::Paused
                        | multi_launcher::pinboard::live::PinLiveStatus::SourceClosed
                        | multi_launcher::pinboard::live::PinLiveStatus::Cancelled
                        | multi_launcher::pinboard::live::PinLiveStatus::Error(_)
                ))
            }))
            .children(self.live_status.as_ref().map(|status| {
                button("pin-live-resume", "Resume", Control::ResumeLive, cx).disabled(!matches!(
                    status,
                    multi_launcher::pinboard::live::PinLiveStatus::Paused
                ))
            }))
            .child(button(
                "pin-topmost",
                if controls.topmost {
                    "On Top ✓"
                } else {
                    "On Top"
                },
                Control::Topmost,
                cx,
            ))
            .child(button(
                "pin-click-through",
                if controls.click_through {
                    "Click-Through ✓"
                } else {
                    "Click-Through"
                },
                Control::ClickThrough,
                cx,
            ).tooltip(RECOVERY_HINT))
            .child(button("pin-opacity-down", "−", Control::Opacity(-10), cx))
            .child(format!("Opacity {}%", controls.opacity))
            .child(Slider::new(&self.opacity_slider).accessibility_label("Pin opacity")
                .disabled(self.mount.is_none()).w(px(150.)).h(px(24.)))
            .child(button("pin-opacity-up", "+", Control::Opacity(10), cx))
            .child(button(
                "pin-opacity-reset",
                "Reset opacity",
                Control::ResetOpacity,
                cx,
            ))
            .children((!self.native_confirmed).then_some("Native controls awaiting confirmation"))
            .child(
                Button::new("screenshot-pin-close")
                    .label("Close")
                    .on_click(cx.listener(|view, _, window, cx| {
                        if let Some(mount) = view.mount
                            && window.window_handle().window_id() == mount.mount.0
                            && checked_native_window(window).ok().flatten() == Some(mount.mount.1)
                            && view
                                .owner
                                .update(cx, |root, _| {
                                    root.pinboard_host
                                        .windows
                                        .get(&mount.id)
                                        .is_some_and(|host| {
                                            if host.mount != mount {
                                                return false;
                                            }
                                            host.active.store(false, Ordering::Release);
                                            true
                                        })
                                })
                                .unwrap_or(false)
                        {
                            window.remove_window();
                        }
                    })),
            );
        let image = self.image.as_ref().map(|image| {
            if let Some(zoom) = displayed_pin_zoom(self.mode, self.zoom) {
                let scale = window.scale_factor().max(f32::EPSILON);
                img(image.clone())
                    .w(px(self.dimensions.0 as f32 * zoom / scale))
                    .h(px(self.dimensions.1 as f32 * zoom / scale))
                    .flex_shrink_0()
            } else {
                img(image.clone()).size_full()
            }
        });
        div()
            .id("screenshot-pin")
            .size_full()
            .flex()
            .flex_col()
            .child(toolbar)
            .child(
                div()
                    .id("pin-image-viewport")
                    .flex_1()
                    .min_h(px(0.))
                    .overflow_scroll()
                    .children(image),
            )
    }
}

// Match the stock static pin's client size limits. The image retains its full
// physical dimensions and the original signed rectangle on the board.
fn client_size(rect: ScreenRect) -> (i32, i32) {
    (
        rect.width.clamp(220, 720) as i32,
        rect.height.clamp(160, 520) as i32,
    )
}

fn geometry(
    rect: ScreenRect,
    metrics: NativeWindowMetrics,
) -> Result<NativeWindowGeometry, String> {
    let scale = metrics.scale_factor;
    if !scale.is_finite() || scale <= 0.0 {
        return Err("Windows reported an invalid screenshot pin DPI.".into());
    }
    let (width, height) = client_size(rect);
    let chrome_width = metrics
        .outer
        .width()
        .saturating_sub(metrics.client_width)
        .max(0);
    let chrome_height = metrics
        .outer
        .height()
        .saturating_sub(metrics.client_height)
        .max(0);
    NativeWindowGeometry::new(
        SavedWindowPosition {
            x: rect.x as f32 / scale,
            y: rect.y as f32 / scale,
        },
        PreferredWindowSize::new(
            width as f32 + chrome_width as f32 / scale,
            height as f32 + chrome_height as f32 / scale,
        )
        .map_err(|error| error.to_string())?,
        scale,
    )
    .map_err(|error| error.to_string())
}

fn seed_bounds(rect: ScreenRect, scale: f32) -> Result<WindowBounds, String> {
    if !scale.is_finite() || scale <= 0. {
        return Err("Windows reported an invalid screenshot pin display scale.".into());
    }
    let (width, height) = client_size(rect);
    Ok(WindowBounds::Windowed(Bounds::new(
        point(px(rect.x as f32 / scale), px(rect.y as f32 / scale)),
        size(px(width as f32), px(height as f32)),
    )))
}

#[cfg(windows)]
fn display_seed(rect: ScreenRect, app: &App) -> Result<(Option<DisplayId>, WindowBounds), String> {
    use windows::Win32::{
        Foundation::POINT,
        Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint},
        UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI},
    };

    // GPUI interprets the client bounds in points on the specified display.
    // The selector delivered signed desktop pixels, including negative origins.
    let point = POINT {
        x: rect.x,
        y: rect.y,
    };
    let monitor = unsafe { MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST) };
    if monitor.is_invalid() {
        return Err("Windows could not identify the screenshot pin display.".into());
    }
    let display = DisplayId::new(monitor.0 as usize as u64);
    if !app
        .displays()
        .iter()
        .any(|candidate| candidate.id() == display)
    {
        return Err("GPUI could not identify the screenshot pin display.".into());
    }
    let (mut x, mut y) = (0, 0);
    // SAFETY: monitor is the live handle just returned for the selected origin.
    unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) }
        .map_err(|error| format!("Could not read screenshot pin display DPI: {error}"))?;
    if x != y {
        return Err("Windows reported unequal screenshot pin display scales.".into());
    }
    Ok((Some(display), seed_bounds(rect, x as f32 / 96.)?))
}

#[cfg(not(windows))]
fn display_seed(rect: ScreenRect, _: &App) -> Result<(Option<DisplayId>, WindowBounds), String> {
    Ok((None, seed_bounds(rect, 1.)?))
}

#[cfg(windows)]
fn pin_frame(native: NativeWindow, install: bool) -> Result<(), String> {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetWindowLongPtrW, SWP_FRAMECHANGED, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos, WS_CAPTION,
            WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_SYSMENU, WS_THICKFRAME,
        },
    };
    if !native_window_is_valid(native) {
        return Err("The screenshot pin window retired while checking its frame.".into());
    }
    // The pinned GPUI PopUp branch supplies the topmost tool-window styles
    // but ignores is_resizable when creating its native frame.
    let hwnd = HWND(native.identity.hwnd as *mut std::ffi::c_void);
    let required = (WS_CAPTION | WS_SYSMENU | WS_THICKFRAME).0;
    let extended = (WS_EX_TOOLWINDOW | WS_EX_TOPMOST).0;
    // SAFETY: this checked, process-owned HWND is held by this GPUI update.
    let current = unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32;
    if install && current & required != required {
        // Preserve unrelated backend flags. Readback below is authoritative
        // because a previous style value of zero is valid for this popup.
        unsafe {
            SetWindowLongPtrW(hwnd, GWL_STYLE, (current | required) as isize);
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
            )
        }
        .map_err(|error| format!("Could not apply the screenshot pin frame: {error}"))?;
    }
    if !native_window_is_valid(native)
        || (unsafe { GetWindowLongPtrW(hwnd, GWL_STYLE) } as u32) & required != required
        || (unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32) & extended != extended
    {
        return Err(
            "Windows did not confirm a resizable, topmost screenshot pin with Close.".into(),
        );
    }
    Ok(())
}

#[cfg(not(windows))]
fn pin_frame(_: NativeWindow, _: bool) -> Result<(), String> {
    Err("Native screenshot pin frames require Windows.".into())
}

#[derive(Default)]
struct PinLayer {
    owned: bool,
    // A borrowed WS_EX_LAYERED style survives reset. Remember our alpha write
    // even when a later window-order change or readback fails.
    alpha_written: bool,
}

#[cfg(any(windows, test))]
impl PinLayer {
    fn plan(&self, layered: bool, desired: NativeControls) -> (bool, Option<u8>) {
        let required = desired.click_through || desired.opacity < 100;
        let retain = required || (layered && !self.owned);
        let alpha = (required || (retain && self.alpha_written))
            .then(|| ((u16::from(desired.opacity) * 255 + 50) / 100) as u8);
        (retain, alpha)
    }
}

#[cfg(windows)]
fn apply_native_controls(
    native: NativeWindow,
    desired: NativeControls,
    layer: &mut PinLayer,
) -> Result<(), String> {
    use windows::Win32::{
        Foundation::{COLORREF, GetLastError, HWND, SetLastError, WIN32_ERROR},
        UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GetLayeredWindowAttributes, GetWindowLongPtrW, LWA_ALPHA,
            SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
            SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, WS_EX_LAYERED,
            WS_EX_TOPMOST, WS_EX_TRANSPARENT,
        },
    };
    if !native_window_is_valid(native) {
        return Err("The screenshot pin window has retired.".into());
    }
    let hwnd = HWND(native.identity.hwnd as *mut std::ffi::c_void);
    // SAFETY: native is the checked process-owned pin HWND, used on the UI thread.
    let read_style = || -> Result<u32, String> {
        unsafe { SetLastError(WIN32_ERROR(0)) };
        let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) } as u32;
        let error = unsafe { GetLastError() };
        if style == 0 && error != WIN32_ERROR(0) {
            return Err(format!("Could not read screenshot pin styles: {error:?}"));
        }
        Ok(style)
    };
    let old = read_style()?;
    let (retain_layer, expected_alpha) = layer.plan(old & WS_EX_LAYERED.0 != 0, desired);
    let mut style = old;
    if retain_layer {
        style |= WS_EX_LAYERED.0;
    } else {
        style &= !WS_EX_LAYERED.0;
    }
    if desired.click_through {
        style |= WS_EX_TRANSPARENT.0;
    } else {
        style &= !WS_EX_TRANSPARENT.0;
    }
    if style != old {
        if !native_window_is_valid(native) {
            return Err("The screenshot pin window has retired.".into());
        }
        unsafe { SetLastError(WIN32_ERROR(0)) };
        let previous = unsafe { SetWindowLongPtrW(hwnd, GWL_EXSTYLE, style as isize) };
        let error = unsafe { GetLastError() };
        if previous == 0 && error != WIN32_ERROR(0) {
            return Err(format!("Could not update screenshot pin styles: {error:?}"));
        }
        if old & WS_EX_LAYERED.0 == 0 && style & WS_EX_LAYERED.0 != 0 {
            layer.owned = true;
        } else if style & WS_EX_LAYERED.0 == 0 {
            *layer = PinLayer::default();
        }
        unsafe {
            SetWindowPos(
                hwnd,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
            )
        }
        .map_err(|error| format!("Could not refresh screenshot pin styles: {error}"))?;
    }
    if !native_window_is_valid(native) {
        return Err("The screenshot pin window has retired.".into());
    }
    if let Some(alpha) = expected_alpha {
        unsafe { SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA) }
            .map_err(|error| format!("Could not apply screenshot pin opacity: {error}"))?;
        layer.alpha_written = true;
    }
    let topmost = read_style()? & WS_EX_TOPMOST.0 != 0;
    if topmost != desired.topmost {
        if !native_window_is_valid(native) {
            return Err("The screenshot pin window has retired.".into());
        }
        let order = HWND((if desired.topmost { -1isize } else { -2isize }) as *mut _);
        unsafe {
            SetWindowPos(
                hwnd,
                order,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE,
            )
        }
        .map_err(|error| format!("Could not change screenshot pin window order: {error}"))?;
    }
    if !native_window_is_valid(native) {
        return Err("The screenshot pin window has retired.".into());
    }
    let actual = read_style()?;
    if (actual & WS_EX_TOPMOST.0 != 0) != desired.topmost
        || (actual & WS_EX_TRANSPARENT.0 != 0) != desired.click_through
        || (actual & WS_EX_LAYERED.0 != 0) != retain_layer
    {
        return Err("Windows did not confirm the screenshot pin controls.".into());
    }
    if let Some(expected) = expected_alpha {
        let mut alpha = 0;
        let mut flags = LWA_ALPHA;
        unsafe { GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags)) }
            .map_err(|error| format!("Could not confirm screenshot pin opacity: {error}"))?;
        if flags.0 & LWA_ALPHA.0 == 0 || alpha != expected {
            return Err("Windows did not confirm screenshot pin opacity.".into());
        }
    }
    if !desired.click_through && desired.opacity == 100 {
        *layer = PinLayer::default();
    }
    Ok(())
}

#[cfg(not(windows))]
fn apply_native_controls(_: NativeWindow, _: NativeControls, _: &mut PinLayer) -> Result<(), String> {
    Err("Native screenshot pin controls require Windows.".into())
}

fn measure(native: NativeWindow) -> Result<NativeWindowMetrics, String> {
    let target = checked_geometry_target(native).ok_or("The screenshot pin HWND is stale.")?;
    native_window_metrics(target, 1.)?.ok_or_else(|| "Missing screenshot pin geometry.".into())
}

fn place(native: NativeWindow, rect: ScreenRect) -> Result<NativeWindowMetrics, String> {
    let target = checked_geometry_target(native).ok_or("The screenshot pin HWND is stale.")?;
    let initial = measure(native)?;
    let restore = |metrics| {
        restore_native_window_geometry(target, Some(geometry(rect, metrics)?), (220, 160), 1.)?
            .ok_or_else(|| "Windows did not confirm screenshot pin placement.".to_owned())
    };
    let placed = restore(initial)?;
    if placed.scale_factor != initial.scale_factor {
        return restore(placed);
    }
    Ok(placed)
}

fn placement_settled(expected: NativeWindowMetrics, actual: NativeWindowMetrics) -> bool {
    actual.outer.is_valid()
        && actual.client_width > 0
        && actual.client_height > 0
        && actual == expected
}

fn settle_first_show(
    before: NativeWindowMetrics,
    shown: NativeWindowMetrics,
    replace: impl FnOnce() -> Result<NativeWindowMetrics, String>,
) -> Result<NativeWindowMetrics, String> {
    if placement_settled(before, shown) {
        return Ok(before);
    }
    let settled = replace()?;
    // At the original DPI the checked, work-area-clamped bounds must be
    // recovered exactly. A monitor change requires fresh frame measurements.
    if settled.scale_factor == before.scale_factor && !placement_settled(before, settled) {
        return Err("Windows changed the screenshot pin placement during first show.".into());
    }
    Ok(settled)
}

fn reveal(
    window: &mut Window,
    app: &mut App,
    mount: Mount,
    rect: ScreenRect,
) -> Result<(), String> {
    let (id, native) = mount;
    pin_frame(native, true)?;
    let before = place(native, rect)?;
    if checked_native_window(window)? != Some(native) || window.window_handle().window_id() != id {
        return Err("The screenshot pin changed during placement.".into());
    }
    // GPUI activate_window queues its original client bounds. First-show
    // through SW_SHOWNOACTIVATE keeps this checked outer placement authoritative.
    set_native_window_visible(native, true)?;
    let shown = measure(native)?;
    let expected = settle_first_show(before, shown, || place(native, rect))?;
    window.bounds_changed(app);
    pin_frame(native, false)?;
    if window.window_handle().window_id() != id
        || checked_native_window(window)? != Some(native)
        || !native_window_is_visible(native)?
        || !placement_settled(expected, measure(native)?)
    {
        return Err("The screenshot pin did not settle at its checked visible bounds.".into());
    }
    Ok(())
}

impl PinWindow {
    fn open(
        root: WeakEntity<RootWindow>,
        id: PinId,
        pin: &Pin,
        app: &mut App,
    ) -> Result<Self, String> {
        let rect = pin.display_bounds();
        let source = pin.current_image_handle().ok_or("The pin has no image.")?;
        let (display_id, bounds) = display_seed(rect, app)?;
        let options = WindowOptions {
            display_id,
            window_bounds: Some(bounds),
            window_min_size: Some(size(px(220.), px(160.))),
            titlebar: Some(TitlebarOptions {
                title: Some(format!("Screenshot Pin {}", id.get()).into()),
                ..Default::default()
            }),
            kind: WindowKind::PopUp,
            is_resizable: true,
            is_minimizable: false,
            show: false,
            focus: false,
            ..Default::default()
        };
        let (window, view) = gpui_kit::open_window(options, app, |window, app| {
            app.new(|cx| PinView::new(root.clone(), source.pixels().dimensions(), pin.live_status(), window, cx))
        })
        .map_err(|error| format!("Could not open the screenshot pin: {error}"))?;
        let admitted = window
            .update(app, |_, window, app| -> Result<Self, String> {
                let native =
                    checked_native_window(window)?.ok_or("Missing screenshot pin HWND.")?;
                let handle = window.window_handle();
                let mount = PinMount {
                    id,
                    mount: (handle.window_id(), native),
                    visibility_revision: 1,
                };
                let close_owner = root.clone();
                let closed = app.on_window_closed(move |app, closed| {
                    if closed == mount.mount.0 {
                        let _ =
                            close_owner.update(app, |root, cx| root.retire_pin_window(mount, cx));
                    }
                });

                let active = Arc::new(std::sync::atomic::AtomicBool::new(true));
                let live_source = pin.live_frame_source();
                let live_wake = live_source
                    .as_ref()
                    .map(|_| Arc::new(HashWakeSignal::default()));
                reveal(window, app, mount.mount, rect)?;
                view.update(app, |view, cx| {
                    view.mount = Some(mount);
                    if let (Some(source), Some(wake)) = (live_source, live_wake.clone()) {
                        let signal = wake.clone();
                        let live_owner = root.clone();
                        source.set_child_wake_notifier(Some(Arc::new(move || signal.notify())));
                        cx.spawn_in(window, async move |view, cx| {
                            let mut last = None;
                            loop {
                                let status = source.status();
                                let cancelled = matches!(status, PinLiveStatus::Cancelled);
                                let frame = source.current_frame();
                                let pixels = if let Some(frame) =
                                    frame.filter(|frame| Some(frame.sequence) != last)
                                {
                                    last = Some(frame.sequence);
                                    cx.background_executor()
                                        .spawn(async move {
                                            screenshot_editor::bgra_for_render_image(
                                                frame.image.pixels(),
                                            )
                                        })
                                        .await
                                } else {
                                    None
                                };
                                if view
                                    .update_in(cx, |view, window, cx| {
                                        if view.mount != Some(mount)
                                            || checked_native_window(window).ok().flatten()
                                                != Some(native)
                                        {
                                            return false;
                                        }
                                        view.live_status = Some(status);
                                        if let Some(pixels) = pixels {
                                            view.dimensions = pixels.dimensions();
                                            if let Some(old) =
                                                view.image.replace(Arc::new(RenderImage::new(
                                                    vec![image_025::Frame::new(pixels)],
                                                )))
                                            {
                                                cx.drop_image(old, None);
                                            }
                                        }
                                        let _ = live_owner.update(cx, |root, cx| {
                                            if root.pinboard_host.windows.get(&id).is_some_and(|host| host.mount == mount && host.active.load(Ordering::Acquire)) {
                                                if cancelled {
                                                    root.pinboard.update(cx, |board, _| board.begin_cancelled_live_retirement(id));
                                                    root.drive_retired_pin_workers(cx);
                                                }
                                                if let Some(list) = &root.pinboard_list_view
                                                    && root.floating_workspace_mount_is_current(pinboard_list::KEY, list.read(cx).mount, cx)
                                                { list.update(cx, |_, cx| cx.notify()); }
                                            }
                                        });
                                        cx.notify();
                                        true
                                    })
                                    .ok()
                                    != Some(true)
                                {
                                    break;
                                }
                                if !wake.wait().await {
                                    break;
                                }
                            }
                            source.set_child_wake_notifier(None);
                        })
                        .detach();
                        return;
                    }
                    let convert = cx.background_executor().spawn(async move {
                        screenshot_editor::bgra_for_render_image(source.pixels())
                    });
                    cx.spawn_in(window, async move |view, cx| {
                        let pixels = convert.await;
                        let _ = view.update_in(cx, |view, window, cx| {
                            if view.mount != Some(mount)
                                || checked_native_window(window).ok().flatten() != Some(native)
                            {
                                return;
                            }
                            let Some(pixels) = pixels else {
                                let _ = root.update(cx, |root, cx| {
                                    if root
                                        .pinboard_host
                                        .windows
                                        .get(&id)
                                        .is_some_and(|pin| pin.mount == mount)
                                    {
                                        root.launcher_search_error = Some(
                                            "The screenshot pin image could not be displayed."
                                                .into(),
                                        );
                                        cx.notify();
                                    }
                                });
                                window.remove_window();
                                return;
                            };
                            view.image =
                                Some(Arc::new(RenderImage::new(vec![image_025::Frame::new(
                                    pixels,
                                )])));
                            let _ = root.update(cx, |root, cx| {
                                if let Some(list) = &root.pinboard_list_view {
                                    list.update(cx, |_, cx| cx.notify());
                                }
                            });
                            cx.notify();
                        });
                    })
                    .detach();
                });
                Ok(Self {
                    mount,
                    window: handle,
                    view: view.clone(),
                    _closed: closed,
                    native_controls: Some(NativeControls {
                        topmost: true,
                        click_through: false,
                        opacity: 100,
                    }),
                    last_confirmed_opacity: 100,
                    native_error: None,
                    layer: PinLayer::default(),
                    active,
                    live_wake,
                })
            })
            .map_err(|error| format!("Could not mount the screenshot pin: {error}"))
            .and_then(|result| result);
        if admitted.is_err() {
            let _ = window.update(app, |_, window, _| window.remove_window());
        }
        admitted
    }

    fn checked(&self, app: &mut App) -> Option<PinMount> {
        self.window
            .update(app, |_, window, app| {
                let (id, native) = self.mount.mount;
                (window.window_handle().window_id() == id
                    && self.view.read(app).mount == Some(self.mount)
                    && checked_native_window(window).ok().flatten() == Some(native)
                    && native_window_is_valid(native))
                .then_some(self.mount)
            })
            .ok()
            .flatten()
    }

    fn release(self, app: &mut App) {
        self.active.store(false, Ordering::Release);
        if let Some(wake) = &self.live_wake {
            wake.close();
        }
        let image = self.view.update(app, |view, _| {
            view.mount = None;
            view.image.take()
        });
        if let Some(image) = image {
            app.drop_image(image, None);
        }
    }
}

// The join task returns a single identity-bearing receipt. Its cancellation
// handle never answers the separate question of whether readback has drained.
type Receipt = (
    PinCaptureIdentity,
    ScreenRect,
    Result<image::RgbaImage, String>,
);

fn stage_receipt(
    board: &mut Pinboard,
    expected: PinCaptureIdentity,
    cancelled: bool,
    (identity, rect, image): Receipt,
) -> Result<bool, String> {
    if cancelled || identity != expected || board.active_capture() != Some(expected) {
        return Ok(false);
    }
    board
        .stage_capture(identity, rect, image?)
        .map_err(|error| error.to_string())?;
    Ok(true)
}

struct Reading {
    cancel: CaptureCancellation,
    result: Arc<Mutex<Option<Receipt>>>,
}

impl Reading {
    fn take(&self) -> Option<Receipt> {
        self.result
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
    }
}

enum Wait {
    Native(Duration),
    Worker,
}

enum Phase {
    Selecting,
    Reading(Reading),
    Live(Option<LivePinAttempt>),
    Restoring { staged: bool },
    Releasing,
}

struct Session {
    selector: PinboardSelection,
    exclusion: Exclusion,
    backend: Arc<dyn ScreenCaptureBackend>,
    phase: Phase,
    live: bool,
    cancelled: bool,
    error: Option<String>,
    wake: Arc<HashWakeSignal>,
    _permit: EffectPermit,
}

impl Session {
    fn cancel(&mut self) {
        if !self.cancelled {
            self.cancelled = true;
            self.selector.cancel();
            if let Phase::Reading(reading) = &self.phase {
                reading.cancel.cancel();
            }
            if let Phase::Live(Some(attempt)) = &self.phase {
                attempt.cancel();
            }
            self.wake.notify();
        }
    }

    fn fail(&mut self, error: String) {
        self.error.get_or_insert(error);
        self.cancel();
    }

    fn read(
        &mut self,
        board: &mut Pinboard,
        rect: ScreenRect,
        root: Option<Mount>,
        pins: &[PinMount],
        center: ActivityCenter,
        app: &mut App,
    ) -> Result<Reading, String> {
        let identity = self.selector.identity();
        self.exclusion
            .reserve_selection(board, identity, rect, root, pins)?;
        let job = board.start_static_capture(identity, self.backend.clone(), center)?;
        let cancel = job.cancellation();
        let result = Arc::new(Mutex::new(None));
        let completion = result.clone();
        let wake = self.wake.clone();
        app.background_executor()
            .spawn(async move {
                let receipt = job.join_result();
                *completion
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(receipt);
                wake.notify();
            })
            .detach();
        Ok(Reading { cancel, result })
    }

    /// Return None only when the exact shared selector has been released.
    fn poll(
        &mut self,
        board: &mut Pinboard,
        root: Option<Mount>,
        pins: &[PinMount],
        center: ActivityCenter,
        app: &mut App,
        mount: impl FnOnce(PinId, &Pin, &mut App) -> Result<(), String>,
    ) -> Option<Wait> {
        if !self.cancelled
            && matches!(
                self.phase,
                Phase::Selecting | Phase::Reading(_) | Phase::Live(_)
            )
        {
            if exclusive_owners() & !(ExclusiveOwner::VisualSelection as u32) != 0 {
                self.fail("Another desktop operation superseded the screenshot pin.".into());
            } else if let Err(error) = self.exclusion.verify(board, root, pins) {
                self.fail(error);
            }
        }
        if matches!(self.phase, Phase::Selecting) {
            let Some(terminal) = self.selector.poll() else {
                return Some(Wait::Native(SELECTOR_POLL));
            };
            self.phase = Phase::Restoring { staged: false };
            match terminal {
                Ok(Some(rect)) if !self.cancelled => {
                    if self.live {
                        match self
                            .exclusion
                            .reserve_selection(board, self.selector.identity(), rect, root, pins)
                            .and_then(|()| {
                                board.start_native_live_capture(
                                    self.selector.identity(),
                                    rect,
                                    center,
                                )
                            }) {
                            Ok(attempt) => self.phase = Phase::Live(Some(attempt)),
                            Err(error) => self.fail(error),
                        }
                    } else {
                        match self.read(board, rect, root, pins, center, app) {
                            Ok(reading) => self.phase = Phase::Reading(reading),
                            Err(error) => self.fail(error),
                        }
                    }
                }
                Err(error) => self.fail(error),
                _ => self.cancel(),
            }
        }
        if let Phase::Live(attempt) = &mut self.phase {
            let Some(attempt) = attempt.take() else {
                return Some(Wait::Native(SELECTOR_POLL));
            };
            match board.settle_native_live_capture(attempt, self.cancelled) {
                Ok(Some(attempt)) => {
                    self.phase = Phase::Live(Some(attempt));
                    return Some(Wait::Native(SELECTOR_POLL));
                }
                Ok(None) => {
                    self.phase = Phase::Restoring {
                        staged: !self.cancelled,
                    }
                }
                Err(error) => {
                    self.phase = Phase::Restoring { staged: false };
                    self.fail(error);
                }
            }
        }
        if let Phase::Reading(reading) = &self.phase {
            let Some(receipt) = reading.take() else {
                return Some(Wait::Worker);
            };
            self.phase = Phase::Restoring { staged: false };
            match stage_receipt(board, self.selector.identity(), self.cancelled, receipt) {
                Ok(staged) => self.phase = Phase::Restoring { staged },
                Err(error) => self.fail(error),
            }
        }
        if let Phase::Restoring { staged } = self.phase {
            if self.live && self.cancelled {
                board.cancel_capture(self.selector.identity());
            }
            if self.live && (!staged || self.cancelled) && !board.retired_live_workers_drained() {
                return Some(Wait::Native(SELECTOR_POLL));
            }
            match self
                .exclusion
                .restore(board, root, pins, staged && !self.cancelled)
            {
                Err(error) => {
                    self.fail(error);
                    return Some(Wait::Native(RESTORE_RETRY));
                }
                Ok(Some(publication)) => {
                    if let Err(error) =
                        publication.mount(board, |id, snapshot| mount(id, snapshot, app))
                    {
                        self.fail(error);
                    }
                }
                Ok(None) => {}
            }
            self.phase = Phase::Releasing;
        }
        if self.live && self.cancelled && !board.retired_live_workers_drained() {
            return Some(Wait::Native(SELECTOR_POLL));
        }
        if !self.selector.finish(board) {
            self.fail("Screenshot pin selector cleanup is still pending.".into());
            return Some(Wait::Native(RESTORE_RETRY));
        }
        None
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        self.cancel();
        self.wake.close();
    }
}

impl Host {
    pub(super) fn rows(&self, board: &Pinboard, app: &App) -> Vec<ListRow> {
        board
            .pins()
            .filter_map(|pin| {
                let source = pin.current_image_handle()?;
                let host = self.windows.get(&pin.id())?;
                let live_status = pin.live_status();
                let controls_available = host.active.load(Ordering::Acquire)
                    && host.view.read(app).mount == Some(host.mount)
                    && host.window.window_id() == host.mount.mount.0
                    && native_window_is_valid(host.mount.mount.1);
                Some(ListRow {
                    mount: host.mount,
                    dimensions: source.pixels().dimensions(),
                    preview: host.view.read(app).image.clone(),
                    controls: NativeControls::from_pin(pin),
                    confirmed: host.native_controls == Some(NativeControls::from_pin(pin)),
                    opacity_status: opacity_status(pin.opacity_percent(), host.native_controls.map(|c| c.opacity),
                        host.last_confirmed_opacity, host.native_error.as_deref()),
                    controls_available,
                    live_available: live_status.is_some() && controls_available,
                    live_status,
                })
            })
            .collect()
    }

    pub(super) fn is_busy(&self) -> bool {
        self.session.is_some()
    }

    pub(super) fn cancel(&mut self) {
        if let Some(session) = self.session.as_mut() {
            session.cancel();
        }
    }

    pub(super) fn prepare_for_restart(
        &self,
        app: &mut App,
    ) -> Result<Vec<(AnyWindowHandle, NativeWindow)>, String> {
        if self.is_busy() {
            return Err(WAIT.into());
        }
        self.windows
            .values()
            .map(|window| {
                let current = window.checked(app).ok_or(
                    "A screenshot pin is still closing. Retry the restart after it closes.",
                )?;
                Ok((window.window, current.mount.1))
            })
            .collect()
    }

    fn checked_mounts(&self, app: &mut App) -> Result<Vec<PinMount>, String> {
        let mut mounts = Vec::with_capacity(self.windows.len());
        for window in self.windows.values() {
            if let Some(mount) = window.checked(app) {
                mounts.push(mount);
            } else if native_window_is_valid(window.mount.mount.1) {
                return Err(
                    "Capture cancelled because a screenshot pin window could not be verified."
                        .into(),
                );
            }
        }
        Ok(mounts)
    }
}

fn current_list_target(board: &Pinboard, current: PinMount, rendered: PinMount) -> bool {
    current == rendered
        && board
            .get(rendered.id)
            .is_some_and(|pin| pin.current_image_handle().is_some())
}

fn next_opacity(current: u8, delta: i16) -> u8 {
    i16::from(current).saturating_add(delta).clamp(
        i16::from(multi_launcher::pinboard::MIN_PIN_OPACITY_PERCENT),
        i16::from(multi_launcher::pinboard::MAX_PIN_OPACITY_PERCENT),
    ) as u8
}

const MIN_PIN_ZOOM: f32 = 0.1;
const MAX_PIN_ZOOM: f32 = 8.0;

fn valid_pin_zoom(value: f32) -> Option<f32> {
    value.is_finite().then(|| value.clamp(MIN_PIN_ZOOM, MAX_PIN_ZOOM))
}

fn displayed_pin_zoom(mode: PinScaleMode, custom: f32) -> Option<f32> {
    match mode {
        PinScaleMode::Fit => None,
        PinScaleMode::Actual => Some(1.0),
        PinScaleMode::Custom => Some(valid_pin_zoom(custom).unwrap_or(1.0)),
    }
}

fn valid_pin_opacity(value: f32) -> Option<u8> {
    value.is_finite().then(|| value.round().clamp(
        f32::from(multi_launcher::pinboard::MIN_PIN_OPACITY_PERCENT),
        f32::from(multi_launcher::pinboard::MAX_PIN_OPACITY_PERCENT),
    ) as u8)
}

fn next_zoom(current: f32, delta: i16) -> f32 {
    valid_pin_zoom(current + f32::from(delta) / 100.0).unwrap_or(1.0)
}

struct ExportAuthority {
    mount: PinMount,
    active: Arc<std::sync::atomic::AtomicBool>,
}

fn claim_export_with(
    active: &std::sync::atomic::AtomicBool,
    native_valid: impl FnOnce() -> bool,
) -> bool {
    // Each mount has its own retirement flag. The successful atomic operation
    // claims the effect before retirement; a later mount never shares this flag.
    native_valid()
        && active
            .compare_exchange(true, true, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
}

impl ExportAuthority {
    fn claim(&self) -> bool {
        claim_export_with(&self.active, || native_window_is_valid(self.mount.mount.1))
    }
}

fn save_selected_png(
    pixels: &image::RgbaImage,
    mut path: std::path::PathBuf,
    claim: impl FnOnce() -> bool,
) -> Result<(), String> {
    let appended = match path.extension().and_then(|extension| extension.to_str()) {
        None => {
            path.set_extension("png");
            true
        }
        Some(extension) if extension.eq_ignore_ascii_case("png") => false,
        Some(_) => return Err("Screenshot pins can be saved as PNG files.".into()),
    };
    if !claim() {
        return Ok(());
    }
    // The picker confirmed the selected name only. An added extension can
    // resolve to an existing file that the picker never asked to overwrite.
    let file = std::fs::OpenOptions::new()
        .write(true)
        .create(!appended)
        .truncate(!appended)
        .create_new(appended)
        .open(&path)
        .map_err(|error| format!("Could not save {}: {error}", path.display()))?;
    image::ImageEncoder::write_image(
        image::codecs::png::PngEncoder::new(file),
        pixels.as_raw(),
        pixels.width(),
        pixels.height(),
        image::ColorType::Rgba8,
    )
    .map_err(|error| format!("Could not save {}: {error}", path.display()))
}

fn export_image(
    image: multi_launcher::pinboard::PinImageHandle,
    picker: Option<rfd::FileDialog>,
    authority: ExportAuthority,
) -> Result<(), String> {
    if !authority.claim() {
        return Ok(());
    }
    let pixels = image.pixels();
    if let Some(picker) = picker {
        let Some(path) = picker.save_file() else {
            return Ok(());
        };
        if !authority.claim() {
            return Ok(());
        }
        save_selected_png(pixels, path, || authority.claim())
    } else {
        let mut clipboard = arboard::Clipboard::new()
            .map_err(|error| format!("Could not open the image clipboard: {error}"))?;
        if !authority.claim() {
            return Ok(());
        }
        clipboard
            .set_image(arboard::ImageData {
                width: pixels.width() as usize,
                height: pixels.height() as usize,
                bytes: std::borrow::Cow::Borrowed(pixels.as_raw()),
            })
            .map_err(|error| format!("Could not copy screenshot pin: {error}"))
    }
}

impl RootWindow {
    fn apply_pin_control(
        &mut self,
        mount: PinMount,
        action: Control,
        rendered_live: Option<&PinLiveStatus>,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> Option<(NativeControls, bool)> {
        if self.pinboard_host.is_busy() || self.pinboard_host.windows.get(&mount.id)?.mount != mount
            || matches!(action, Control::SetZoom(value) if valid_pin_zoom(value) != Some(value))
            || matches!(action, Control::SetOpacity(value) if !(multi_launcher::pinboard::MIN_PIN_OPACITY_PERCENT
                ..=multi_launcher::pinboard::MAX_PIN_OPACITY_PERCENT).contains(&value))
        {
            return None;
        }
        if let Some(window) = window.as_deref() {
            if window.window_handle().window_id() != mount.mount.0
                || checked_native_window(window).ok().flatten() != Some(mount.mount.1)
            {
                return None;
            }
        } else if self.pinboard_host.windows.get(&mount.id)?.checked(cx) != Some(mount) {
            return None;
        }
        let pin = self.pinboard.read(cx).get(mount.id)?;
        let desired = NativeControls::from_pin(pin).changed(action);
        let image = pin.current_image_handle()?;
        let _permit = self.restart_admission.admit()?;
        match action {
            Control::PauseLive | Control::ResumeLive => {
                let board = self.pinboard.read(cx);
                if rendered_live.is_some_and(|rendered| board.get(mount.id).and_then(Pin::live_status)
                    .and_then(|current| list_live_action(rendered, &current)) != Some(action)) { return None; }
                let applied = if matches!(action, Control::PauseLive) {
                    board.pause_live(mount.id)
                } else {
                    board.resume_live(mount.id)
                };
                if !applied {
                    return None;
                }
                if let Some(list) = &self.pinboard_list_view { list.update(cx, |_, cx| cx.notify()); }
                return Some((
                    desired,
                    self.pinboard_host.windows.get(&mount.id)?.native_controls == Some(desired),
                ));
            }
            Control::Copy | Control::Save => {
                let authority = ExportAuthority {
                    mount,
                    active: self.pinboard_host.windows.get(&mount.id)?.active.clone(),
                };
                let picker = match action {
                    Control::Save => Some(
                        rfd::FileDialog::new()
                            .set_parent(&*window?)
                            .add_filter("PNG image", &["png"])
                            .set_file_name(format!("screenshot-pin-{}.png", mount.id.get())),
                    ),
                    _ => None,
                };
                let task = cx.background_executor().spawn(async move {
                    let _permit = _permit;
                    export_image(image, picker, authority)
                });
                let root = cx.entity().downgrade();
                cx.spawn(async move |_, cx| {
                    if let Err(error) = task.await {
                        let _ = root.update(cx, |root, cx| {
                            root.launcher_search_error = Some(error);
                            cx.notify();
                        });
                    }
                })
                .detach();
                return Some((
                    desired,
                    self.pinboard_host.windows.get(&mount.id)?.native_controls == Some(desired),
                ));
            }
            _ => {}
        }
        self.pinboard.update(cx, |board, cx| {
            if let Some(pin) = board.get_mut(mount.id) {
                pin.set_always_on_top(desired.topmost);
                pin.set_click_through(desired.click_through);
                let _ = pin.set_opacity_percent(desired.opacity);
                match action {
                    Control::SetZoom(value) => { let _ = pin.set_zoom(value); }
                    Control::Zoom(delta) => { let _ = pin.set_zoom(next_zoom(pin.zoom(), delta)); }
                    _ => {}
                }
                cx.notify();
            }
        });
        let host = self.pinboard_host.windows.get_mut(&mount.id)?;
        if !matches!(action, Control::Fit | Control::Actual | Control::Custom | Control::Zoom(_) | Control::SetZoom(_)) {
            if let Err(error) = acknowledge_native(
                &mut host.native_controls,
                desired,
                apply_native_controls(mount.mount.1, desired, &mut host.layer),
            ) {
                host.native_error = Some(error.clone());
                self.launcher_search_error = Some(error);
            } else {
                host.native_error = None;
                host.last_confirmed_opacity = desired.opacity;
            }
        }
        let confirmed = host.native_controls == Some(desired);
        if let Some(list) = &self.pinboard_list_view {
            list.update(cx, |_, cx| cx.notify());
        }
        cx.notify();
        Some((desired, confirmed))
    }
}

/// Resolve each rendered receipt against the live board. Release the root
/// update before removing windows so native close observers can retire their
/// exact models and images, even when closing a batch from the list.
pub(super) fn close_from_list(
    root: &WeakEntity<RootWindow>,
    list: floating_workspace::MountIdentity,
    requested: &[PinMount],
    parent: &mut Window,
    app: &mut App,
) {
    let Ok(Some((permit, windows))) = root.update(app, |root, cx| {
        if root.pinboard_host.is_busy()
            || root.checked_pin_root(parent).is_none()
            || !root.floating_workspace_mount_is_current(pinboard_list::KEY, list, cx)
            || !parent.is_window_active()
            || parent.has_active_dialog(cx)
            || parent.has_active_prompt()
        {
            return None;
        }
        let permit = root.restart_admission.admit()?;
        let windows = requested
            .iter()
            .filter_map(|mount| {
                let host = root.pinboard_host.windows.get(&mount.id)?;
                current_list_target(root.pinboard.read(cx), host.mount, *mount).then_some((
                    host.window,
                    *mount,
                    host.active.clone(),
                ))
            })
            .collect::<Vec<_>>();
        Some((permit, windows))
    }) else {
        return;
    };
    for (handle, mount, active) in windows {
        let closed = handle.update(app, |_, window, _| {
            if window.window_handle().window_id() != mount.mount.0
                || checked_native_window(window).ok().flatten() != Some(mount.mount.1)
                || !native_window_is_valid(mount.mount.1)
            {
                return false;
            }
            active.store(false, Ordering::Release);
            window.remove_window();
            true
        });
        if !matches!(closed, Ok(true)) {
            let _ = root.update(app, |root, cx| {
                if root
                    .pinboard_host
                    .windows
                    .get(&mount.id)
                    .is_some_and(|host| host.mount == mount)
                {
                    root.launcher_search_error = Some(format!(
                        "Could not verify screenshot pin {} before closing it.",
                        mount.id.get()
                    ));
                    cx.notify();
                }
            });
        }
    }
    drop(permit);
}

pub(super) fn recover_from_list(
    root: &WeakEntity<RootWindow>,
    list: floating_workspace::MountIdentity,
    requested: &[PinMount],
    parent: &mut Window,
    app: &mut App,
) {
    let _ = root.update(app, |root, cx| {
        if root.pinboard_host.is_busy()
            || root.checked_pin_root(parent).is_none()
            || !root.floating_workspace_mount_is_current(pinboard_list::KEY, list, cx)
            || !parent.is_window_active()
            || parent.has_active_dialog(cx)
            || parent.has_active_prompt()
        {
            return;
        }
        for mount in requested {
            if let Some((controls, confirmed)) =
                root.apply_pin_control(*mount, Control::Recover, None, None, cx)
                && let Some(host) = root.pinboard_host.windows.get(&mount.id)
            {
                host.view.update(cx, |view, cx| {
                    if view.mount == Some(*mount) {
                        view.controls = controls;
                        view.native_confirmed = confirmed;
                        cx.notify();
                    }
                });
            }
        }
    });
}

pub(super) enum ListChange<'a> {
    Live(&'a PinLiveStatus),
    Opacity { rendered: u8, value: Option<u8> },
    Toggle { field: ListToggle, rendered: NativeControls, checked: bool },
}

#[derive(Clone, Copy)]
pub(super) enum ListToggle { Topmost, ClickThrough }

fn list_toggle_action(list_current: bool, pin_current: bool, rendered: NativeControls,
    current: NativeControls, field: ListToggle, checked: bool) -> Option<Control> {
    if !list_current || !pin_current || rendered != current { return None; }
    match field {
        ListToggle::Topmost if current.topmost != checked => Some(Control::Topmost),
        ListToggle::ClickThrough if current.click_through != checked => Some(Control::ClickThrough),
        _ => None,
    }
}

fn list_opacity_action(list_current: bool, pin_current: bool, rendered: u8, current: u8, value: Option<u8>) -> Option<Control> {
    if !list_current || !pin_current || rendered != current { return None; }
    match value {
        None => Some(Control::ResetOpacity),
        Some(value) if (multi_launcher::pinboard::MIN_PIN_OPACITY_PERCENT
            ..=multi_launcher::pinboard::MAX_PIN_OPACITY_PERCENT).contains(&value) =>
            Some(Control::Opacity(i16::from(value) - i16::from(current))),
        _ => None,
    }
}

pub(super) fn change_from_list(
    root: &WeakEntity<RootWindow>,
    list: floating_workspace::MountIdentity,
    revision: u64,
    requested: PinMount,
    change: ListChange<'_>,
    parent: &mut Window,
    app: &mut App,
) {
    let _ = root.update(app, |root, cx| {
        let Some((_, native)) = root.checked_pin_root(parent) else { return; };
        #[cfg(windows)]
        if root.root_visibility.has_current_visibility_request() { return; }
        let list_current = root.floating_workspace_mount_is_current(pinboard_list::KEY, list, cx)
            && root.floating_workspace.focused_window() == Some(pinboard_list::KEY);
        if root.pinboard_host.is_busy() || root.restart_admission.is_fenced()
            || !json_utility::native_host_current(&root.root_visibility, revision, Some(native), false)
            || current_foreground_identity() != Some(native.identity) || !parent.is_window_active()
            || parent.has_active_dialog(cx) || parent.has_active_prompt()
            || !root.external_owner_is_current(parent.focused(cx).as_ref(), parent, cx)
        { return; }
        let Some(host) = root.pinboard_host.windows.get(&requested.id) else { return; };
        let pin_current = host.active.load(Ordering::Acquire)
            && current_list_target(root.pinboard.read(cx), host.mount, requested);
        let Some(pin) = root.pinboard.read(cx).get(requested.id) else { return; };
        let (action, live) = match change {
            ListChange::Toggle { field, rendered, checked } => {
                let Some(action) = list_toggle_action(list_current, pin_current, rendered,
                    NativeControls::from_pin(pin), field, checked) else { return; };
                (action, None)
            }
            ListChange::Live(rendered) => {
                let Some(action) = pin.live_status()
                    .and_then(|current| admitted_list_live_action(list_current, pin_current, host.mount, requested, rendered, &current)) else { return; };
                (action, Some(rendered))
            }
            ListChange::Opacity { rendered, value } => {
                let Some(action) = list_opacity_action(list_current, pin_current, rendered, pin.opacity_percent(), value) else { return; };
                (action, None)
            }
        };
        if let Some((controls, confirmed)) = root.apply_pin_control(requested, action, live, None, cx) {
            if let Some(host) = root.pinboard_host.windows.get(&requested.id) {
                let status = root.pinboard.read(cx).get(requested.id).and_then(Pin::live_status);
                host.view.update(cx, |view, cx| {
                    if view.mount == Some(requested) {
                        view.controls = controls;
                        view.native_confirmed = confirmed;
                        view.live_status = status;
                        cx.notify();
                    }
                });
            }
            cx.notify();
        }
    });
}

impl RootWindow {
    fn drive_retired_pin_workers(&mut self, cx: &mut Context<Self>) {
        let workers = self.pinboard.read(cx).claim_live_retirements();
        for worker in workers {
            cx.spawn(async move |root, cx| {
                let result = cx.background_executor().spawn(async move { worker.join() }).await;
                if let Err(error) = result { tracing::error!(%error, "Could not retire live pin"); }
                let _ = root.update(cx, |root, cx| {
                    root.pinboard.update(cx, |board, cx| {
                        board.retired_live_workers_drained();
                        cx.notify();
                    });
                });
            }).detach();
        }
    }

    pub(super) fn cancel_pin_for_close(&mut self, cx: &mut Context<Self>) {
        self.restart_status = Some(WAIT.into());
        self.pinboard_host.cancel();
        cx.notify();
    }

    fn retire_pin_window(&mut self, mount: PinMount, cx: &mut Context<Self>) {
        let host = &mut self.pinboard_host;
        if host
            .windows
            .get(&mount.id)
            .is_none_or(|current| current.mount != mount)
        {
            return;
        }
        host.cancel();
        if let Some(window) = host.windows.remove(&mount.id) {
            window.release(cx);
            self.pinboard.update(cx, |board, cx| {
                board.close(mount.id);
                cx.notify();
            });
            self.drive_retired_pin_workers(cx);
            if let Some(list) = &self.pinboard_list_view {
                list.update(cx, |_, cx| cx.notify());
            }
            cx.notify();
        }
    }

    fn checked_pin_root(&self, window: &Window) -> Option<Mount> {
        let native = self.native_window?;
        let id = self.root_window?.window_id();
        (id == window.window_handle().window_id()
            && checked_native_window(window).ok().flatten() == Some(native)
            && native_window_is_valid(native))
        .then_some((id, native))
    }

    pub(super) fn begin_static_pin(
        &mut self,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        self.begin_pin(permit, window, cx, false)
    }
    pub(super) fn begin_live_pin(
        &mut self,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<bool, String> {
        self.begin_pin(permit, window, cx, true)
    }

    fn begin_pin(
        &mut self,
        permit: EffectPermit,
        window: &mut Window,
        cx: &mut Context<Self>,
        live: bool,
    ) -> Result<bool, String> {
        if self.pinboard_host.is_busy() {
            return Ok(false);
        }
        self.recording.admit_capture()?;
        let root = self
            .checked_pin_root(window)
            .ok_or("The screenshot pin launcher changed.")?;
        if self
            .enabled_plugins
            .as_ref()
            .is_some_and(|plugins| !plugins.contains("pinboard"))
            || self
                .plugin_membership_pending
                .is_some_and(|plugin| plugin.id() == "pinboard")
            || !multi_launcher::settings::provider_search_capability_enabled(
                self.enabled_capabilities.as_ref(),
                "pinboard",
            )
            || self.coordinate_commands.is_busy()
            || self.screen_draw_host.is_busy()
            || self.ocr_session.is_some()
            || self.color_pick.is_busy()
            || self.screenshot_countdown.is_busy()
            || self.image_crop_screenshot.is_some()
            || self.mkmacro_position_picker_active(cx)
            || exclusive_owners() != 0
            || !self.floating_workspace_host_is_current()
            || !window.is_window_active()
            || window.has_active_dialog(cx)
            || window.has_active_prompt()
            || context_stack_has_primary(&window.context_stack(), "PopupMenu")
        {
            return Err(
                "Activate the launcher and finish other screen operations before pinning.".into(),
            );
        }
        #[cfg(windows)]
        if self.root_visibility.has_current_visibility_request() {
            return Err("Wait for the launcher visibility change before pinning.".into());
        }
        if self.restart_admission.is_fenced() {
            return Err("The launcher is restarting.".into());
        }
        #[cfg(windows)]
        let backend: Arc<dyn ScreenCaptureBackend> =
            Arc::new(multi_launcher::mkmacro::WindowsScreenCaptureBackend::system());
        #[cfg(not(windows))]
        let backend = multi_launcher::mkmacro::Backends::unsupported().screenshot_capture;
        let desktop = backend
            .virtual_desktop()
            .map_err(|error| error.to_string())?;
        let pins = self.pinboard_host.checked_mounts(cx)?;
        let overlay = self.mkmacro_region_overlay.get_or_init(Default::default);
        let mut selector = self.pinboard.update(cx, |board, _| {
            if live {
                overlay.reserve_pinboard_live_selection(board)
            } else {
                overlay.reserve_pinboard_selection(board)
            }
        })?;
        let identity = selector.identity();
        let exclusion = match Exclusion::new(
            self.pinboard.read(cx),
            identity,
            root,
            &self.root_visibility,
            desktop,
            pins.clone(),
        ) {
            Ok(exclusion) => exclusion,
            Err(error) => {
                self.pinboard.update(cx, |board, _| {
                    board.cancel_capture(identity);
                    selector.finish(board);
                });
                return Err(error);
            }
        };
        let wake = Arc::new(HashWakeSignal::default());
        let session = self.pinboard_host.session.insert(Session {
            selector,
            exclusion,
            backend,
            live,
            phase: Phase::Restoring { staged: false },
            cancelled: false,
            error: None,
            wake: wake.clone(),
            _permit: permit,
        });
        let board = self.pinboard.read(cx);
        let started = session
            .exclusion
            .hide(board, Some(root), &pins)
            .and_then(|()| session.selector.dispatch(board, desktop));
        match &started {
            Ok(()) => session.phase = Phase::Selecting,
            Err(error) => session.fail(error.clone()),
        }
        // Use an app task so a retiring root HWND cannot orphan the session.
        cx.spawn(async move |root, cx| {
            loop {
                let Ok(Some(delay)) =
                    root.update(cx, |root, cx| root.poll_static_pin(identity, cx))
                else {
                    break;
                };
                let timer = match delay {
                    Wait::Native(delay) => Some(cx.background_executor().timer(delay)),
                    Wait::Worker => None,
                };
                if !screen_draw_capture::wait(&wake, timer).await {
                    break;
                }
            }
        })
        .detach();
        started.map(|()| true)
    }

    fn poll_static_pin(
        &mut self,
        identity: PinCaptureIdentity,
        cx: &mut Context<Self>,
    ) -> Option<Wait> {
        if self.pinboard_host.session.as_ref()?.selector.identity() != identity {
            return None;
        }
        if self.restart_admission.is_fenced()
            || self
                .enabled_plugins
                .as_ref()
                .is_some_and(|plugins| !plugins.contains("pinboard"))
            || self
                .plugin_membership_pending
                .is_some_and(|plugin| plugin.id() == "pinboard")
            || !multi_launcher::settings::provider_search_capability_enabled(
                self.enabled_capabilities.as_ref(),
                "pinboard",
            )
        {
            self.pinboard_host.cancel();
        }
        let checked = self.root_window.and_then(|handle| {
            handle
                .update(cx, |_, window, _| self.checked_pin_root(window))
                .ok()
                .flatten()
        });
        let exclusion = &self.pinboard_host.session.as_ref()?.exclusion;
        let original = exclusion.root_mount();
        let mounts = exclusion
            .resolve_root(checked, native_window_is_valid(original.1))
            .and_then(|root| {
                self.pinboard_host
                    .checked_mounts(cx)
                    .map(|pins| (root, pins))
            });
        let (root, pins) = match mounts {
            Ok(mounts) => mounts,
            Err(error) => {
                // Cancel any outstanding selection/read, but retain every
                // ticket until the temporarily unavailable host is checked.
                self.pinboard_host.cancel();
                if self.launcher_search_error.as_ref() != Some(&error) {
                    self.launcher_search_error = Some(error);
                    cx.notify();
                }
                return Some(Wait::Native(RESTORE_RETRY));
            }
        };
        let owner = cx.weak_entity();
        let center = self.activity_center.clone();
        let Host { session, windows } = &mut self.pinboard_host;
        let active = session.as_mut()?;
        let progress = self.pinboard.update(cx, |board, app| {
            active.poll(board, root, &pins, center, app, |id, snapshot, app| {
                let mounted = PinWindow::open(owner, id, snapshot, app)?;
                windows.insert(id, mounted);
                Ok(())
            })
        });
        if let Some(error) = active.error.as_ref()
            && self.launcher_search_error.as_ref() != Some(error)
        {
            self.launcher_search_error = Some(error.clone());
            cx.notify();
        }
        if progress.is_none() {
            session.take();
            if self.restart_status.as_deref() == Some(WAIT) {
                self.restart_status = None;
            }
            self.pinboard.update(cx, |_, cx| cx.notify());
            if let Some(list) = &self.pinboard_list_view {
                list.update(cx, |_, cx| cx.notify());
            }
            cx.notify();
        }
        self.drive_retired_pin_workers(cx);
        progress
    }

    /// Normal Close is gated until cancellation restores every current mount.
    /// A forced app quit destroys GPUI windows before awaiting observers. Move
    /// the actual board into the drain so it cannot drop image reservations
    /// while Windows is still selecting or copying pixels.
    pub(super) fn shutdown_pin_capture(
        &mut self,
        cx: &mut Context<Self>,
    ) -> Option<impl Future<Output = ()> + use<>> {
        for (_, window) in std::mem::take(&mut self.pinboard_host.windows) {
            window.release(cx);
        }
        let mut session = self.pinboard_host.session.take();
        if let Some(session) = &mut session {
            session.cancel();
            session.wake.close();
        }
        let mut board = self.pinboard.update(cx, |board, _| std::mem::take(board));
        let executor = cx.background_executor().clone();
        Some(async move {
            while let Some(session) = &mut session {
                let drained = match &mut session.phase {
                    Phase::Selecting => session.selector.poll().is_some(),
                    Phase::Reading(reading) => reading.take().is_some(),
                    Phase::Live(attempt) => {
                        if let Some(attempt) = attempt.take() {
                            let _ = board.settle_native_live_capture(attempt, true);
                        }
                        board.retired_live_workers_drained()
                    }
                    Phase::Restoring { .. } | Phase::Releasing => true,
                };
                if drained {
                    session.phase = Phase::Releasing;
                    // No HWND can be restored after app quit. Exclusion's
                    // native owner commits hidden on drop.
                    board.cancel_capture(session.selector.identity());
                    if session.selector.finish(&board) {
                        break;
                    }
                }
                executor.timer(SELECTOR_POLL).await;
            }
            // Joining live workers may wait for the native frame callback.
            executor
                .spawn(async move {
                    drop(board);
                })
                .await;
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Control, ForegroundIdentity, NativeControls, NativeWindow, NativeWindowMetrics, PinMount,
        Pinboard, ScreenRect, WindowBounds, WindowId, acknowledge_native, claim_export_with,
        client_size, current_list_target, geometry, next_opacity, next_zoom, placement_settled,
        save_selected_png, seed_bounds, settle_first_show, stage_receipt,
    };
    use multi_launcher::pinboard::PinCaptureOperationId;
    use multi_launcher::utility_geometry_binding::NativeWindowRect;

    #[test]
    fn export_rejects_retired_or_invalid_native_mount_at_claim() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let active = AtomicBool::new(true);
        assert!(!claim_export_with(&active, || false));
        assert!(claim_export_with(&active, || true));
        assert!(!claim_export_with(&active, || {
            active.store(false, Ordering::Release);
            true
        }));
        assert!(!claim_export_with(&active, || true));
    }

    #[test]
    fn save_rechecks_authority_and_never_clobbers_an_appended_extension() {
        let directory = tempfile::tempdir().unwrap();
        let selected = directory.path().join("pin");
        let png = selected.with_extension("png");
        let pixels = image::RgbaImage::from_pixel(1, 1, image::Rgba([1, 2, 3, 4]));
        std::fs::write(&png, b"existing").unwrap();
        assert!(save_selected_png(&pixels, selected.clone(), || true).is_err());
        assert_eq!(std::fs::read(&png).unwrap(), b"existing");
        std::fs::remove_file(&png).unwrap();
        save_selected_png(&pixels, selected.clone(), || false).unwrap();
        assert!(!png.exists());
        save_selected_png(&pixels, selected, || true).unwrap();
        assert_eq!(image::open(png).unwrap().to_rgba8(), pixels);
    }

    #[test]
    fn native_controls_require_acknowledgement_and_recovery_preserves_other_settings() {
        let original = NativeControls {
            topmost: false,
            click_through: true,
            opacity: 40,
        };
        let recovered = original.changed(Control::Recover);
        assert_eq!(
            recovered,
            NativeControls {
                click_through: false,
                ..original
            }
        );
        let mut confirmed = Some(original);
        assert!(
            acknowledge_native(&mut confirmed, recovered, Err("native failure".into())).is_err()
        );
        assert_eq!(confirmed, None);
        acknowledge_native(&mut confirmed, recovered, Ok(())).unwrap();
        assert_eq!(confirmed, Some(recovered));
        assert_eq!(next_opacity(10, -10), 10);
        assert_eq!(next_opacity(99, i16::MAX), 100);
        assert_eq!(next_zoom(0.1, -10), 0.1);
        assert_eq!(next_zoom(8.0, 10), 8.0);
    }

    #[test]
    fn pin_scale_modes_and_slider_bounds_preserve_physical_zoom() {
        use super::{PinScaleMode, displayed_pin_zoom, valid_pin_opacity, valid_pin_zoom};
        assert_eq!(displayed_pin_zoom(PinScaleMode::Fit, 3.0), None);
        assert_eq!(displayed_pin_zoom(PinScaleMode::Actual, 3.0), Some(1.0));
        assert_eq!(displayed_pin_zoom(PinScaleMode::Custom, 3.0), Some(3.0));
        assert_eq!(valid_pin_zoom(0.01), Some(0.1));
        assert_eq!(valid_pin_zoom(12.0), Some(8.0));
        assert_eq!(valid_pin_zoom(f32::NAN), None);
        assert_eq!(valid_pin_zoom(f32::INFINITY), None);
        assert_eq!(valid_pin_opacity(9.0), Some(10));
        assert_eq!(valid_pin_opacity(101.0), Some(100));
        assert_eq!(valid_pin_opacity(42.6), Some(43));
        assert_eq!(valid_pin_opacity(f32::NAN), None);
    }

    #[test]
    fn pin_opacity_slider_changes_only_the_requested_native_control() {
        let original = NativeControls { topmost: false, click_through: true, opacity: 80 };
        assert_eq!(original.changed(Control::SetOpacity(37)), NativeControls { opacity: 37, ..original });
        assert_eq!(original.changed(Control::SetOpacity(0)).opacity, 10);
        assert_eq!(original.changed(Control::SetOpacity(255)).opacity, 100);
    }

    #[test]
    fn export_lease_preserves_original_pixels_after_pin_retirement() {
        let mut board = Pinboard::default();
        let identity = board
            .reserve_capture(PinCaptureOperationId::new(9).unwrap())
            .unwrap();
        let rect = ScreenRect::new(-12, -8, 2, 1);
        board.reserve_selected_rect(identity, rect).unwrap();
        let pixels = image::RgbaImage::from_raw(2, 1, vec![1, 2, 3, 4, 5, 6, 7, 8]).unwrap();
        board.stage_capture(identity, rect, pixels).unwrap();
        let id = board.commit_capture(identity).unwrap();
        let lease = board.get(id).unwrap().snapshot().unwrap().image_handle();
        assert!(board.close(id));
        assert_eq!(lease.pixels().as_raw(), &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(board.image_bytes(), 8);
        drop(lease);
        assert_eq!(board.image_bytes(), 0);
    }

    #[test]
    fn pin_opacity_reset_restores_borrowed_alpha_without_removing_the_style() {
        use super::PinLayer;
        let opaque = NativeControls { topmost: true, click_through: false, opacity: 100 };
        let dim = NativeControls { opacity: 50, ..opaque };
        let untouched = PinLayer::default();
        assert_eq!(untouched.plan(true, opaque), (true, None));
        assert_eq!(untouched.plan(false, opaque), (false, None));
        assert_eq!(untouched.plan(true, dim), (true, Some(128)));
        let borrowed = PinLayer { owned: false, alpha_written: true };
        assert_eq!(borrowed.plan(true, opaque), (true, Some(255)));
        assert_eq!(borrowed.plan(false, opaque), (false, None));
        let owned = PinLayer { owned: true, alpha_written: true };
        assert_eq!(owned.plan(true, opaque), (false, None));
        for layer in [&owned, &borrowed] {
            assert_eq!(layer.plan(true, NativeControls { click_through: true, ..opaque }),
                (true, Some(255)));
        }
    }

    #[test]
    fn pin_list_toggles_require_the_rendered_controls_and_exact_live_row() {
        use super::{ListToggle, list_toggle_action};
        let initial = NativeControls { topmost: true, click_through: false, opacity: 65 };
        for (field, checked, expected) in [
            (ListToggle::Topmost, false, NativeControls { topmost: false, ..initial }),
            (ListToggle::ClickThrough, true, NativeControls { click_through: true, ..initial }),
        ] {
            let request = |list, pin, current, value| list_toggle_action(list, pin, initial, current, field, value);
            assert!(request(false, true, initial, checked).is_none());
            assert!(request(true, false, initial, checked).is_none());
            assert!(request(true, true, initial, !checked).is_none());
            assert!(request(true, true, expected, checked).is_none());
            assert!(request(true, true, NativeControls { opacity: 66, ..initial }, checked).is_none());
            let action = request(true, true, initial, checked).unwrap();
            assert_eq!(initial.changed(action), expected);
            assert_eq!(expected.changed(Control::Recover), NativeControls { click_through: false, ..expected });
        }
    }

    #[test]
    fn pin_list_opacity_reports_failure_without_claiming_native_success() {
        use super::opacity_status;
        assert_eq!(opacity_status(48, Some(48), 48, None), "Opacity applied: 48%");
        let failed = opacity_status(37, None, 48, Some("native error"));
        assert!(failed.contains("requested: 37%"));
        assert!(failed.contains("awaiting native confirmation"));
        assert!(failed.contains("native error"));
        assert!(failed.contains("last successful: 48%"));
        assert!(!failed.contains("applied"));
        assert_eq!(opacity_status(37, Some(48), 48, None),
            "Opacity requested: 37% · current native value: 48%");
        assert_eq!(opacity_status(37, Some(37), 37, None), "Opacity applied: 37%");
    }

    #[test]
    fn pin_list_opacity_rejects_stale_rows_and_keeps_failed_writes_unconfirmed() {
        use super::list_opacity_action;
        let initial = NativeControls { topmost: true, click_through: true, opacity: 70 };
        let mut pins = [(initial, Some(initial)); 2];
        let mut writes = Vec::new();
        let mut apply = |list, pin, rendered, value, result: Result<(), String>| {
            let (desired, confirmed) = &mut pins[0];
            let action = list_opacity_action(list, pin, rendered, desired.opacity, value)?;
            *desired = desired.changed(action);
            writes.push(*desired);
            let _ = acknowledge_native(confirmed, *desired, result);
            Some((*desired, *confirmed))
        };
        assert_eq!(apply(false, true, 70, None, Ok(())), None);
        assert_eq!(apply(true, false, 70, None, Ok(())), None);
        assert_eq!(apply(true, true, 69, None, Ok(())), None);
        assert_eq!(apply(true, true, 70, Some(101), Ok(())), None);
        let dim = NativeControls { opacity: 43, ..initial };
        assert_eq!(apply(true, true, 70, Some(43), Err("rejected".into())), Some((dim, None)));
        assert_eq!(apply(true, true, 70, None, Ok(())), None);
        let reset = NativeControls { opacity: 100, ..initial };
        assert_eq!(apply(true, true, 43, None, Ok(())), Some((reset, Some(reset))));
        assert_eq!(writes, [dim, reset]);
        assert_eq!(pins[1], (initial, Some(initial)));
    }

    #[test]
    fn pin_window_list_close_rejects_reused_windows_and_retired_models() {
        let mut board = Pinboard::default();
        let identity = board
            .reserve_capture(PinCaptureOperationId::new(10).unwrap())
            .unwrap();
        let rect = ScreenRect::new(-34, -51, 1, 1);
        board.reserve_selected_rect(identity, rect).unwrap();
        board
            .stage_capture(identity, rect, image::RgbaImage::new(1, 1))
            .unwrap();
        let id = board.commit_capture(identity).unwrap();
        let native = NativeWindow {
            identity: ForegroundIdentity {
                hwnd: 11,
                process_id: 7,
                thread_id: 5,
            },
        };
        let rendered = PinMount {
            id,
            mount: (WindowId::from(1), native),
            visibility_revision: 3,
        };
        assert!(current_list_target(&board, rendered, rendered));
        let identity = board.reserve_capture(PinCaptureOperationId::new(11).unwrap()).unwrap();
        board.reserve_selected_rect(identity, rect).unwrap();
        board.stage_capture(identity, rect, image::RgbaImage::new(1, 1)).unwrap();
        let sibling = PinMount { id: board.commit_capture(identity).unwrap(), ..rendered };
        assert!(current_list_target(&board, sibling, sibling));
        assert!(super::list_opacity_action(
            true, current_list_target(&board, sibling, rendered), 100, 100, Some(40)
        ).is_none());
        let reused = PinMount {
            mount: (WindowId::from(2), native),
            ..rendered
        };
        assert!(!current_list_target(&board, reused, rendered));
        let superseded = PinMount {
            visibility_revision: 4,
            ..rendered
        };
        assert!(!current_list_target(&board, superseded, rendered));
        assert!(board.close(id));
        assert!(!current_list_target(&board, rendered, rendered));
        assert!(current_list_target(&board, sibling, sibling));
    }

    #[test]
    fn pin_list_live_toggle_rejects_stale_status_mount_terminal_and_retired_list() {
        use super::{admitted_list_live_action, list_live_status_label, list_live_toggle_available, list_live_toggle_label, PinLiveStatus};
        use super::super::utility_mount::MountOwner;
        struct FakeLive {
            status: PinLiveStatus,
            effects: usize,
        }
        impl FakeLive {
            fn click(&mut self, list_current: bool, pin_current: bool, current: PinMount, rendered: PinMount, status: &PinLiveStatus) -> bool {
                match admitted_list_live_action(list_current, pin_current, current, rendered, status, &self.status) {
                    Some(Control::PauseLive) => self.status = PinLiveStatus::Paused,
                    Some(Control::ResumeLive) => self.status = PinLiveStatus::Live,
                    _ => return false,
                }
                self.effects += 1;
                true
            }
        }
        let mut board = Pinboard::default();
        let identity = board.reserve_capture(PinCaptureOperationId::new(19).unwrap()).unwrap();
        let rect = ScreenRect::new(0, 0, 1, 1);
        board.reserve_selected_rect(identity, rect).unwrap();
        board.stage_capture(identity, rect, image::RgbaImage::new(1, 1)).unwrap();
        let id = board.commit_capture(identity).unwrap();
        let native = NativeWindow { identity: ForegroundIdentity { hwnd: 11, process_id: 7, thread_id: 5 } };
        let mount = PinMount { id, mount: (WindowId::from(1), native), visibility_revision: 3 };
        let reused = PinMount { mount: (WindowId::from(2), native), ..mount };
        let replaced = PinMount { visibility_revision: 4, ..mount };
        let list = MountOwner::default();
        let list_receipt = list.attach();
        let mut session = FakeLive { status: PinLiveStatus::Live, effects: 0 };
        assert_eq!(list_live_status_label(&session.status), "Live");
        assert_eq!(list_live_toggle_label(&session.status), "Pause");
        assert!(!session.click(list_receipt.is_current(), false, mount, mount, &PinLiveStatus::Live));
        assert!(!session.click(list_receipt.is_current(), true, reused, mount, &PinLiveStatus::Live));
        assert!(!session.click(list_receipt.is_current(), true, replaced, mount, &PinLiveStatus::Live));
        assert!(session.click(list_receipt.is_current(), true, mount, mount, &PinLiveStatus::Live));
        assert_eq!(list_live_status_label(&session.status), "Paused");
        assert_eq!(list_live_toggle_label(&session.status), "Resume");
        assert!(!session.click(list_receipt.is_current(), true, mount, mount, &PinLiveStatus::Live));
        assert!(session.click(list_receipt.is_current(), true, mount, mount, &PinLiveStatus::Paused));
        session.status = PinLiveStatus::TemporarilyUnavailable("minimized".into());
        assert_eq!(list_live_status_label(&session.status), "Temporarily unavailable · minimized");
        assert!(!session.click(list_receipt.is_current(), true, mount, mount, &PinLiveStatus::Live));
        let status = session.status.clone();
        assert!(session.click(list_receipt.is_current(), true, mount, mount, &status));
        for terminal in [PinLiveStatus::SourceClosed, PinLiveStatus::Cancelled, PinLiveStatus::Error("lost".into())] {
            session.status = terminal.clone();
            assert!(!list_live_toggle_available(&terminal));
            assert!(!session.click(list_receipt.is_current(), true, mount, mount, &terminal));
        }
        assert_eq!(list_live_status_label(&PinLiveStatus::SourceClosed), "Source closed · frozen frame");
        assert_eq!(list_live_status_label(&PinLiveStatus::Cancelled), "Capture cancelled · frozen frame");
        assert_eq!(list_live_status_label(&PinLiveStatus::Error("lost".into())), "Error · lost");
        list.retire();
        session.status = PinLiveStatus::Paused;
        assert!(!session.click(list_receipt.is_current(), true, mount, mount, &PinLiveStatus::Paused));
        let reopened = list.attach();
        assert!(reopened.is_current());
        assert!(!session.click(list_receipt.is_current(), true, mount, mount, &PinLiveStatus::Paused));
        assert_eq!(session.effects, 3);
    }

    #[test]
    fn pin_window_rejects_cancelled_and_superseded_pixels_before_staging() {
        let mut board = Pinboard::default();
        let rect = ScreenRect::new(-10, -40, 3, 2);
        let operation = PinCaptureOperationId::new(12).unwrap();
        let stale = board.reserve_capture(operation).unwrap();
        assert!(board.cancel_capture(stale));
        let current = board.reserve_capture(operation).unwrap();
        board.reserve_selected_rect(current, rect).unwrap();
        let receipt = |id| (id, rect, Ok(image::RgbaImage::new(3, 2)));
        assert!(!stage_receipt(&mut board, current, false, receipt(stale)).unwrap());
        assert!(!stage_receipt(&mut board, stale, false, receipt(stale)).unwrap());
        assert!(!stage_receipt(&mut board, current, true, receipt(current)).unwrap());
        assert!(board.commit_capture(current).is_err());
        assert_eq!(board.pending_bytes(), 24);
        assert!(stage_receipt(&mut board, current, false, receipt(current)).unwrap());
        let id = board.commit_capture(current).unwrap();
        let upload = board.get(id).unwrap().snapshot().unwrap().image_handle();
        assert!(board.close(id));
        assert_eq!(board.image_bytes(), 24);
        drop(upload);
        assert_eq!(board.image_bytes(), 0);
    }

    #[test]
    fn pin_window_seeds_signed_display_and_rechecks_first_show_recentring() {
        let rect = ScreenRect::new(-1200, -150, 540, 420);
        let WindowBounds::Windowed(bounds) = seed_bounds(rect, 1.5).unwrap() else {
            panic!("a screenshot pin must open in a window");
        };
        assert_eq!(bounds.origin.x.as_f32(), -800.);
        assert_eq!(bounds.origin.y.as_f32(), -100.);
        assert_eq!(bounds.size.width.as_f32(), 540.);
        assert!(seed_bounds(rect, f32::NAN).is_err());
        let before = NativeWindowMetrics {
            outer: NativeWindowRect {
                left: -1200,
                top: -150,
                right: -366,
                bottom: 540,
            },
            client_width: 810,
            client_height: 630,
            scale_factor: 1.5,
        };
        let centered = NativeWindowMetrics {
            outer: NativeWindowRect {
                left: 400,
                top: 200,
                right: 1234,
                bottom: 890,
            },
            ..before
        };
        assert_eq!(
            settle_first_show(before, before, || panic!("unexpected move")).unwrap(),
            before
        );
        assert_eq!(
            settle_first_show(before, centered, || Ok(before)).unwrap(),
            before
        );
        assert!(settle_first_show(before, centered, || Ok(centered)).is_err());
        let different_dpi = NativeWindowMetrics {
            scale_factor: 1.,
            ..centered
        };
        assert!(!placement_settled(before, different_dpi));
        assert!(
            settle_first_show(before, different_dpi, || Err("placement failed".into())).is_err()
        );
    }

    #[test]
    fn pin_window_uses_signed_physical_origin_and_stock_client_limits() {
        let rect = ScreenRect::new(-1851, -177, 3100, 8);
        let metrics = NativeWindowMetrics {
            outer: NativeWindowRect {
                left: 20,
                top: 10,
                right: 644,
                bottom: 470,
            },
            client_width: 600,
            client_height: 400,
            scale_factor: 1.5,
        };
        let bounds = geometry(rect, metrics).unwrap();
        assert_eq!(bounds.position.x * bounds.scale_factor, -1851.);
        assert_eq!(bounds.position.y * bounds.scale_factor, -177.);
        assert_eq!((bounds.size.width, bounds.size.height), (736., 200.));
        assert_eq!(client_size(ScreenRect::new(-2, -3, 1, 900)), (220, 520));
        assert!(
            geometry(
                rect,
                NativeWindowMetrics {
                    scale_factor: 0.,
                    ..metrics
                }
            )
            .is_err()
        );
    }
}
