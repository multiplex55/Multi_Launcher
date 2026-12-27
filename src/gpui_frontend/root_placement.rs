//! Saved launcher client size and optional static outer placement.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RootPlacement {
    pub initial_client: (i32, i32),
    startup_client: (i32, i32),
    follow_mouse: bool,
    position: Option<(i32, i32)>,
    client_size: Option<(i32, i32)>,
}

impl RootPlacement {
    pub(super) fn with_preferences(self, follow_mouse: bool, enabled: bool, position: Option<(i32, i32)>, size: Option<(i32, i32)>) -> Self {
        let (enabled, position, size) = multi_launcher::settings::normalize_static_window_config(follow_mouse, enabled, position, size);
        Self { follow_mouse, position: enabled.then_some(position).flatten(), client_size: enabled.then_some(size.filter(|(w, h)| *w > 0 && *h > 0).map(|(w, h)| (w.max(320), h.max(160)))).flatten(), ..self }
    }
    pub fn from_settings(settings: &multi_launcher::settings::Settings) -> Self {
        let valid = |size: (i32, i32)| size.0 > 0 && size.1 > 0;
        let clamp = |size: (i32, i32)| (size.0.max(320), size.1.max(160));
        Self {
            startup_client: settings.window_size.unwrap_or((400, 220)),
            follow_mouse: settings.follow_mouse,
            initial_client: clamp(
                settings
                    .window_size
                    .filter(|size| valid(*size))
                    .unwrap_or((400, 220)),
            ),
            position: None,
            client_size: None,
        }.with_preferences(settings.follow_mouse, settings.static_location_enabled, settings.static_pos, settings.static_size)
    }
    fn has_static(self) -> bool {
        self.position.is_some() || self.client_size.is_some()
    }
}

#[derive(Clone, Copy)]
pub(super) enum PlacementEdge {
    Startup,
    Reveal,
}

fn mouse_position(cursor: Option<(f32, f32)>, basis: (i32, i32), scale: f32) -> Option<(i32, i32)> {
    let (x, y) = multi_launcher::window_manager::cursor_centered_position(
        cursor?,
        (basis.0 as f32, basis.1 as f32),
    );
    let convert = |value: f32| {
        let physical = f64::from(value * scale).round();
        (physical.is_finite() && physical >= i32::MIN as f64 && physical <= i32::MAX as f64)
            .then_some(physical as i32)
    };
    Some((convert(x)?, convert(y)?))
}

fn client_basis(
    edge: PlacementEdge,
    startup: (i32, i32),
    metrics: NativeWindowMetrics,
) -> (i32, i32) {
    match edge {
        PlacementEdge::Startup => startup,
        PlacementEdge::Reveal => (
            (metrics.client_width as f32 / metrics.scale_factor) as i32,
            (metrics.client_height as f32 / metrics.scale_factor) as i32,
        ),
    }
}

pub(super) fn should_place_reveal(was_visible: bool, desired_visible: bool, current: bool) -> bool {
    !was_visible && desired_visible && current
}

impl RootWindow {
    pub(super) fn apply_launcher_topmost(&mut self, desired: bool, _cx: &mut Context<Self>) -> Result<(), String> {
        #[cfg(windows)]
        {
            // Settings may be detached. Only the launcher's startup binding is authoritative.
            let native = self.native_window.ok_or("The launcher has no native window.")?;
            let result = set_window_topmost(native, desired, || {
                self.root_window.is_some() && self.native_window == Some(native)
                    && !self.root_visibility.retired.load(Ordering::Acquire)
                    && !self.restart_admission.is_fenced()
            }, || true);
            if let Some(enabled) = launcher_overlap_policy(desired, &result) {
                self.set_launcher_level_policy(enabled, _cx);
            }
            result.map_err(|failure| failure.message)?;
            self.radial_runtime.set_launcher_topmost(desired);
        }
        #[cfg(not(windows))]
        let _ = desired;
        Ok(())
    }
}

#[cfg(any(windows, test))]
#[derive(Debug)]
pub(super) struct TopmostFailure {
    pub message: String,
    pub write_unconfirmed: bool,
}

#[cfg(any(windows, test))]
fn launcher_overlap_policy(desired: bool, result: &Result<bool, TopmostFailure>) -> Option<bool> {
    match result {
        Ok(_) => Some(desired),
        // Either direction can leave the launcher pinned. Protect the active
        // utility until the next confirmed setting without retrying the write.
        Err(failure) if failure.write_unconfirmed => Some(true),
        Err(_) => None,
    }
}

#[cfg(any(windows, test))]
fn checked_topmost_change(
    desired: bool,
    current: impl Fn() -> bool,
    mut read: impl FnMut() -> Result<bool, String>,
    change: impl FnOnce(bool) -> Result<(), String>,
) -> Result<bool, TopmostFailure> {
    let failed = |message| TopmostFailure { message, write_unconfirmed: false };
    let check = || current().then_some(()).ok_or_else(|| failed("The window is no longer current.".into()));
    check()?;
    let previous = read().map_err(failed)?;
    check()?;
    if previous == desired {
        return Ok(false);
    }
    change(desired).map_err(failed)?;
    check()?;
    let applied = read();
    check()?;
    let applied = applied.map_err(|message| TopmostFailure { message, write_unconfirmed: true })?;
    if applied != desired {
        return Err(failed("Windows did not apply the Always on top setting.".into()));
    }
    Ok(true)
}

#[cfg(windows)]
pub(super) fn level_target_current(native: NativeWindow) -> bool {
    // SAFETY: GetCurrentThreadId has no preconditions.
    native.identity.process_id == std::process::id()
        && native.identity.thread_id == unsafe { windows::Win32::System::Threading::GetCurrentThreadId() }
        && native_window_is_valid(native)
}

#[cfg(windows)]
pub(super) fn read_topmost(native: NativeWindow) -> Result<bool, String> {
    use windows::Win32::{
        Foundation::{ERROR_SUCCESS, GetLastError, HWND, SetLastError},
        UI::WindowsAndMessaging::{GWL_EXSTYLE, GetWindowLongPtrW, WS_EX_TOPMOST},
    };
    let hwnd = HWND(native.identity.hwnd as *mut _);
    // SAFETY: callers check both HWND identity and GUI thread before and after
    // the read. A zero extended style is valid unless Windows also set an error.
    let style = unsafe {
        SetLastError(ERROR_SUCCESS);
        GetWindowLongPtrW(hwnd, GWL_EXSTYLE)
    };
    if style == 0 {
        let error = unsafe { GetLastError() };
        if error != ERROR_SUCCESS {
            return Err(format!("Could not read window style (Windows error {}).", error.0));
        }
    }
    Ok(style as u32 & WS_EX_TOPMOST.0 != 0)
}

#[cfg(windows)]
pub(super) fn set_window_topmost(
    native: NativeWindow,
    desired: bool,
    live: impl Fn() -> bool,
    before_change: impl FnOnce() -> bool,
) -> Result<bool, TopmostFailure> {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER,
            SWP_NOSIZE, SetWindowPos,
        },
    };
    let hwnd = HWND(native.identity.hwnd as *mut _);
    let current = || live() && level_target_current(native);
    checked_topmost_change(desired, current, || read_topmost(native), |topmost| {
        if !before_change() {
            return Err("The requested window level is no longer current.".into());
        }
        // SAFETY: only change the verified window's z-order. No activation, geometry,
        // visibility or owner repositioning is requested.
        unsafe {
            SetWindowPos(hwnd, if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST },
                0, 0, 0, 0, SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_NOOWNERZORDER)
        }.map_err(|error| format!("Could not set Always on top: {error}"))
    })
}

#[cfg(windows)]
pub(super) fn apply_placement(
    placement: RootPlacement,
    window: NativeWindow,
    edge: PlacementEdge,
    current: impl Fn() -> bool,
) -> Result<(), String> {
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOOWNERZORDER, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
        },
    };
    if !placement.follow_mouse && !placement.has_static() {
        return Ok(());
    }
    if !current() || !native_window_is_valid(window) {
        return Err("launcher placement request is stale".into());
    }
    let metrics = native_window_metrics(
        checked_geometry_target(window).ok_or("missing launcher HWND")?,
        1.0,
    )?
    .ok_or("launcher window metrics are unavailable")?;
    if placement.follow_mouse {
        let basis = client_basis(edge, placement.startup_client, metrics);
        let Some((x, y)) = mouse_position(
            multi_launcher::window_manager::current_mouse_position(),
            basis,
            metrics.scale_factor,
        ) else {
            return Ok(());
        };
        if !current() || !native_window_is_valid(window) {
            return Err("launcher placement request is stale".into());
        }
        return unsafe {
            SetWindowPos(
                HWND(window.identity.hwnd as *mut _),
                HWND::default(),
                x,
                y,
                0,
                0,
                SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_NOSIZE,
            )
        }
        .map_err(|error| format!("Windows rejected launcher placement: {error}"));
    }
    let scaled = |value: i32| -> Result<i32, String> {
        let n = (value as f64 * metrics.scale_factor as f64).round();
        if !n.is_finite() || n < i32::MIN as f64 || n > i32::MAX as f64 {
            Err("saved launcher geometry is outside the native range".into())
        } else {
            Ok(n as i32)
        }
    };
    let (x, y) = placement
        .position
        .map(|(x, y)| Ok::<_, String>((scaled(x)?, scaled(y)?)))
        .transpose()?
        .unwrap_or((0, 0));
    let (w, h) = placement
        .client_size
        .map(|(w, h)| {
            let chrome_w = metrics
                .outer
                .width()
                .saturating_sub(metrics.client_width)
                .max(0);
            let chrome_h = metrics
                .outer
                .height()
                .saturating_sub(metrics.client_height)
                .max(0);
            Ok::<_, String>((
                scaled(w)?
                    .checked_add(chrome_w)
                    .ok_or("launcher width overflow")?,
                scaled(h)?
                    .checked_add(chrome_h)
                    .ok_or("launcher height overflow")?,
            ))
        })
        .transpose()?
        .unwrap_or((0, 0));
    let mut flags = SWP_NOACTIVATE | SWP_NOZORDER | SWP_NOOWNERZORDER;
    if placement.position.is_none() {
        flags |= SWP_NOMOVE;
    }
    if placement.client_size.is_none() {
        flags |= SWP_NOSIZE;
    }
    if !current() || !native_window_is_valid(window) {
        return Err("launcher placement request is stale".into());
    }
    unsafe {
        SetWindowPos(
            HWND(window.identity.hwnd as *mut _),
            HWND::default(),
            x,
            y,
            w,
            h,
            flags,
        )
    }
    .map_err(|error| format!("Windows rejected launcher placement: {error}"))
}

#[cfg(test)]
mod tests {
    use super::{PlacementEdge, RootPlacement, client_basis, mouse_position, should_place_reveal};
    use crate::gpui_frontend::{NativeWindowMetrics, NativeWindowRect};
    use multi_launcher::settings::Settings;

    #[test]
    fn launcher_topmost_changes_once_in_each_direction_and_skips_matching_styles() {
        use std::cell::Cell;
        for desired in [true, false] {
            let style = Cell::new(!desired);
            assert!(super::checked_topmost_change(desired, || true, || Ok(style.get()), |value| {
                assert_eq!(value, desired);
                style.set(value);
                Ok(())
            }).unwrap());
            assert_eq!(style.get(), desired);
            assert!(!super::checked_topmost_change(desired, || true, || Ok(style.get()), |_| unreachable!()).unwrap());
        }
    }

    #[test]
    fn launcher_topmost_rejects_stale_owner_and_unconfirmed_native_updates() {
        use super::checked_topmost_change;
        use std::cell::Cell;
        assert!(checked_topmost_change(true, || false, || unreachable!(), |_| unreachable!()).is_err());
        let current = Cell::new(true);
        assert!(checked_topmost_change(true, || current.get(), || {
            current.set(false);
            Ok(false)
        }, |_| unreachable!()).is_err());
        current.set(true);
        assert!(checked_topmost_change(true, || current.get(), || Ok(false), |_| {
            current.set(false);
            Ok(())
        }).is_err());
        assert!(checked_topmost_change(false, || true, || Err("style unavailable".into()), |_| unreachable!()).is_err());
        assert!(checked_topmost_change(true, || true, || Ok(false), |_| Err("denied".into())).is_err());
        assert!(checked_topmost_change(true, || true, || Ok(false), |_| Ok(())).is_err());
        let mut reads = [Ok(true), Err("readback failed".to_owned())].into_iter();
        let failure = checked_topmost_change(false, || true, || reads.next().unwrap(), |_| Ok(())).unwrap_err();
        assert!(failure.write_unconfirmed);
        assert_eq!(failure.message, "readback failed");
    }

    #[test]
    fn launcher_topmost_protects_utilities_after_unconfirmed_launcher_write() {
        use super::{checked_topmost_change, launcher_overlap_policy};
        for desired in [true, false] {
            let mut reads = [Ok(!desired), Err("readback failed".to_owned())].into_iter();
            let result = checked_topmost_change(desired, || true, || reads.next().unwrap(), |_| Ok(()));
            assert_eq!(launcher_overlap_policy(desired, &result), Some(true));
            assert_eq!(result.unwrap_err().message, "readback failed");
            assert_eq!(launcher_overlap_policy(desired, &Ok(false)), Some(desired));
            let rejected = checked_topmost_change(desired, || false, || unreachable!(), |_| unreachable!());
            assert_eq!(launcher_overlap_policy(desired, &rejected), None);
        }
    }

    #[test]
    fn launcher_topmost_tracks_only_successful_elevation_with_failed_readback() {
        use super::checked_topmost_change;
        let mut reads = [Ok(false), Err("readback failed".to_owned())].into_iter();
        let failure = checked_topmost_change(true, || true, || reads.next().unwrap(), |_| Ok(())).unwrap_err();
        assert!(failure.write_unconfirmed);
        let failed = checked_topmost_change(true, || true, || Ok(false), |_| Err("denied".into())).unwrap_err();
        assert!(!failed.write_unconfirmed);
        let failed = checked_topmost_change(true, || true, || Err("missing".into()), |_| unreachable!()).unwrap_err();
        assert!(!failed.write_unconfirmed);
    }

    #[test]
    fn saved_placement_normalizes_partial_values_and_follow_mouse() {
        let mut settings = Settings::default();
        settings.window_size = None;
        assert_eq!(
            RootPlacement::from_settings(&settings).initial_client,
            (400, 220)
        );
        settings.window_size = Some((120, 240));
        settings.follow_mouse = false;
        settings.static_location_enabled = true;
        settings.static_pos = Some((-50, 10));
        settings.static_size = Some((0, 300));
        let placement = RootPlacement::from_settings(&settings);
        assert_eq!(placement.initial_client, (320, 240));
        assert_eq!(placement.position, Some((-50, 10)));
        assert_eq!(placement.client_size, None);
        settings.static_size = Some((500, 300));
        assert_eq!(
            RootPlacement::from_settings(&settings).client_size,
            Some((500, 300))
        );
        settings.static_pos = None;
        assert_eq!(RootPlacement::from_settings(&settings).position, None);
        assert_eq!(
            RootPlacement::from_settings(&settings).client_size,
            Some((500, 300))
        );
        settings.static_location_enabled = false;
        assert!(!RootPlacement::from_settings(&settings).has_static());
        settings.static_location_enabled = true;
        settings.follow_mouse = true;
        assert!(!RootPlacement::from_settings(&settings).has_static());
        assert!(RootPlacement::from_settings(&settings).follow_mouse);
        assert!(should_place_reveal(false, true, true));
        assert!(!should_place_reveal(true, true, true));
        assert!(!should_place_reveal(false, true, false));
    }

    #[test]
    fn acknowledged_preferences_change_only_future_reveal_policy() {
        let initial = RootPlacement::from_settings(&Settings::default());
        let changed = initial.with_preferences(false, true, Some((-120, 45)), Some((640, 480)));
        assert_eq!(changed.initial_client, initial.initial_client);
        assert_eq!(changed.startup_client, initial.startup_client);
        assert_eq!(changed.position, Some((-120, 45)));
        assert_eq!(changed.client_size, Some((640, 480)));
        assert!(!should_place_reveal(true, true, true));
        assert!(should_place_reveal(false, true, true));
        assert!(!should_place_reveal(false, true, false));
    }

    #[test]
    fn mouse_placement_uses_stock_signed_formula_and_edge_basis() {
        let metrics = NativeWindowMetrics {
            outer: NativeWindowRect {
                left: -500,
                top: 0,
                right: 500,
                bottom: 800,
            },
            client_width: 1201,
            client_height: 601,
            scale_factor: 1.5,
        };
        let startup = (401, 221);
        assert_eq!(
            client_basis(PlacementEdge::Startup, startup, metrics),
            startup
        );
        assert_eq!(
            client_basis(PlacementEdge::Reveal, startup, metrics),
            (800, 400)
        );
        assert_eq!(
            mouse_position(Some((-100.0, 50.0)), startup, 1.5),
            Some((-451, -91))
        );
        assert_eq!(
            mouse_position(Some((-100.0, 50.0)), (800, 400), 1.5),
            Some((-750, -225))
        );
        assert_eq!(mouse_position(None, startup, 1.5), None);
        assert_eq!(
            mouse_position(Some((-299.0, 0.0)), (401, 0), 160.0_f32 / 96.0),
            Some((-833, 0))
        );
    }
}
