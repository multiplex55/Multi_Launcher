//! One launcher-owned static capture and its independently closable pin windows.

use super::pinboard_capture::{Exclusion, Mount, PinMount};
use super::*;
use multi_launcher::{
    activity::ActivityCenter,
    gui::mkmacro_dialog::visual_capture_workflow::PinboardSelection,
    hotkey::launcher_invocation::{ExclusiveOwner, exclusive_owners},
    mkmacro::{ScreenCaptureBackend, ScreenRect},
    pinboard::{PinCaptureIdentity, PinId, PinSnapshot, Pinboard, capture::CaptureCancellation},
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
}

pub(super) struct ListRow {
    pub mount: PinMount,
    pub dimensions: (u32, u32),
    pub preview: Option<Arc<RenderImage>>,
}

struct PinView {
    image: Option<Arc<RenderImage>>,
    mount: Option<Mount>,
}

impl Render for PinView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("screenshot-pin")
            .size_full()
            .flex()
            .flex_col()
            .child(
                div().flex().justify_end().p_1().child(
                    Button::new("screenshot-pin-close")
                        .label("Close")
                        .on_click(cx.listener(|view, _, window, _| {
                            if let Some((id, native)) = view.mount
                                && window.window_handle().window_id() == id
                                && checked_native_window(window).ok().flatten() == Some(native)
                            {
                                window.remove_window();
                            }
                        })),
                ),
            )
            .child(
                div().flex_1().min_h(px(0.)).overflow_hidden().children(
                    self.image
                        .as_ref()
                        .map(|image| img(image.clone()).size_full()),
                ),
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
        snapshot: &PinSnapshot,
        app: &mut App,
    ) -> Result<Self, String> {
        let rect = snapshot.capture_screen_rect();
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
        let (window, view) = gpui_kit::open_window(options, app, |_, app| {
            app.new(|_| PinView {
                image: None,
                mount: None,
            })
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
                let source = snapshot.image_handle();
                view.update(app, |view, cx| {
                    view.mount = Some(mount.mount);
                    let convert = cx.background_executor().spawn(async move {
                        screenshot_editor::bgra_for_render_image(source.pixels())
                    });
                    cx.spawn_in(window, async move |view, cx| {
                        let pixels = convert.await;
                        let _ = view.update_in(cx, |view, window, cx| {
                            if view.mount != Some(mount.mount)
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
                reveal(window, app, mount.mount, rect)?;
                Ok(Self {
                    mount,
                    window: handle,
                    view: view.clone(),
                    _closed: closed,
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
                    && self.view.read(app).mount == Some((id, native))
                    && checked_native_window(window).ok().flatten() == Some(native)
                    && native_window_is_valid(native))
                .then_some(self.mount)
            })
            .ok()
            .flatten()
    }

    fn release(self, app: &mut App) {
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
    Restoring { staged: bool },
    Releasing,
}

struct Session {
    selector: PinboardSelection,
    exclusion: Exclusion,
    backend: Arc<dyn ScreenCaptureBackend>,
    phase: Phase,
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
        mount: impl FnOnce(PinId, &PinSnapshot, &mut App) -> Result<(), String>,
    ) -> Option<Wait> {
        if !self.cancelled && matches!(self.phase, Phase::Selecting | Phase::Reading(_)) {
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
                    match self.read(board, rect, root, pins, center, app) {
                        Ok(reading) => self.phase = Phase::Reading(reading),
                        Err(error) => self.fail(error),
                    }
                }
                Err(error) => self.fail(error),
                _ => self.cancel(),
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
                let snapshot = pin.snapshot()?;
                let host = self.windows.get(&pin.id())?;
                Some(ListRow {
                    mount: host.mount,
                    dimensions: snapshot.physical_dimensions(),
                    preview: host.view.read(app).image.clone(),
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
            .is_some_and(|pin| pin.snapshot().is_some())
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
                current_list_target(root.pinboard.read(cx), host.mount, *mount)
                    .then_some((host.window, *mount))
            })
            .collect::<Vec<_>>();
        Some((permit, windows))
    }) else {
        return;
    };
    for (handle, mount) in windows {
        let closed = handle.update(app, |_, window, _| {
            if window.window_handle().window_id() != mount.mount.0
                || checked_native_window(window).ok().flatten() != Some(mount.mount.1)
                || !native_window_is_valid(mount.mount.1)
            {
                return false;
            }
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

impl RootWindow {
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
        let mut selector = self
            .pinboard
            .update(cx, |board, _| overlay.reserve_pinboard_selection(board))?;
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
        let mut session = self.pinboard_host.session.take()?;
        session.cancel();
        session.wake.close();
        let mut board = self.pinboard.update(cx, |board, _| std::mem::take(board));
        let executor = cx.background_executor().clone();
        Some(async move {
            loop {
                let drained = match &session.phase {
                    Phase::Selecting => session.selector.poll().is_some(),
                    Phase::Reading(reading) => reading.take().is_some(),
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
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ForegroundIdentity, NativeWindow, NativeWindowMetrics, PinMount, Pinboard, ScreenRect,
        WindowBounds, WindowId, client_size, current_list_target, geometry, placement_settled,
        seed_bounds, settle_first_show, stage_receipt,
    };
    use multi_launcher::pinboard::PinCaptureOperationId;
    use multi_launcher::utility_geometry_binding::NativeWindowRect;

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
