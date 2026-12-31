/// A direct snapshot of the foreground window before launcher activation.
#[derive(Clone, PartialEq, Eq)]
pub struct ExternalForegroundWindow {
    pub(crate) hwnd: isize,
    pub(crate) process_id: u32,
    pub(crate) thread_id: u32,
    pub(crate) title: Option<String>,
}

impl ExternalForegroundWindow {
    /// Native identity recorded before the launcher acquired focus.
    pub fn identity(&self) -> (usize, u32, u32) {
        (self.hwnd as usize, self.process_id, self.thread_id)
    }

    /// Compare the captured observation with a native window receipt.
    pub fn matches_identity(&self, hwnd: usize, process_id: u32, thread_id: u32) -> bool {
        self.hwnd as usize == hwnd && self.process_id == process_id && self.thread_id == thread_id
    }
}

/// Exact native keyboard destination, captured while it is already in the
/// foreground. The initial checked path accepts standard Windows Edit controls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExternalKeyboardTarget {
    hwnd: usize,
    process: u32,
    thread: u32,
    focus: usize,
}

impl ExternalKeyboardTarget {
    pub fn capture(hwnd: usize, process: u32, thread: u32) -> Option<Self> {
        observe_keyboard_target(hwnd, process, thread)
    }

    pub fn window(self) -> (usize, u32, u32) {
        (self.hwnd, self.process, self.thread)
    }

    pub fn is_current(self) -> bool {
        observe_keyboard_target(self.hwnd, self.process, self.thread) == Some(self)
    }

    /// Check a physical screen point against this exact writable Edit control.
    /// This is an observation only. Call immediately before a checked pointer action.
    pub fn allows_pointer_at(&self, x: i32, y: i32) -> bool {
        #[cfg(windows)]
        { pointer_allowed(*self, x, y) }
        #[cfg(not(windows))]
        { let _ = (x, y); false }
    }
}

#[cfg(any(windows, test))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct PhysicalClientBounds {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[cfg(any(windows, test))]
fn pointer_matches(
    target: ExternalKeyboardTarget,
    current: Option<ExternalKeyboardTarget>,
    hit: usize,
    bounds: Option<PhysicalClientBounds>,
    idle: bool,
    x: i32,
    y: i32,
) -> bool {
    current == Some(target) && target.focus != target.hwnd && hit == target.focus
        && idle && bounds.is_some_and(|b| x >= b.left && x < b.right && y >= b.top && y < b.bottom)
}

#[cfg(windows)]
fn pointer_allowed(target: ExternalKeyboardTarget, x: i32, y: i32) -> bool {
    use windows::Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::ClientToScreen,
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
            WindowsAndMessaging::{GetClientRect, WindowFromPoint},
        },
    };

    struct PhysicalDpi(DPI_AWARENESS_CONTEXT);
    impl Drop for PhysicalDpi {
        fn drop(&mut self) {
            // SAFETY: the previous context belongs to this synchronous call's thread.
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }

    // Keep point, hit testing and client-to-screen conversion in physical pixels.
    // If the thread cannot enter this context, the coordinate comparison is unsafe.
    let previous = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
    if previous.0.is_null() { return false; }
    let _dpi = PhysicalDpi(previous);
    let observe = || observe_keyboard_target(target.hwnd, target.process, target.thread);
    if observe() != Some(target) || !pointer_interaction_idle(target) { return false; }

    let focus = HWND(target.focus as *mut _);
    let mut client = RECT::default();
    // SAFETY: the revalidated HWND is used only for synchronous geometry queries,
    // and each output points to a live local value.
    if unsafe { GetClientRect(focus, &mut client) }.is_err() { return false; }
    let mut origin = POINT { x: client.left, y: client.top };
    let mut end = POINT { x: client.right, y: client.bottom };
    if !unsafe { ClientToScreen(focus, &mut origin) }.as_bool()
        || !unsafe { ClientToScreen(focus, &mut end) }.as_bool()
    { return false; }
    let bounds = PhysicalClientBounds { left: origin.x, top: origin.y, right: end.x, bottom: end.y };

    // Recheck focus and identity after the geometry query. An overlapping window
    // or a new capture/menu state must also prevent delivery.
    let current = observe();
    let hit = unsafe { WindowFromPoint(POINT { x, y }) }.0 as usize;
    pointer_matches(target, current, hit, Some(bounds), pointer_interaction_idle(target), x, y)
}

#[cfg(windows)]
fn pointer_interaction_idle(target: ExternalKeyboardTarget) -> bool {
    use windows::Win32::UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_CONTROL, VK_LBUTTON, VK_LWIN, VK_MBUTTON, VK_MENU, VK_RBUTTON,
            VK_RWIN, VK_SHIFT, VK_XBUTTON1, VK_XBUTTON2,
        },
        WindowsAndMessaging::{
            GUI_INMENUMODE, GUI_INMOVESIZE, GUI_POPUPMENUMODE, GUI_SYSTEMMENUMODE, GUITHREADINFO,
            GetGUIThreadInfo,
        },
    };
    let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    // SAFETY: info has the required size and lives through the synchronous query.
    if unsafe { GetGUIThreadInfo(target.thread, &mut info) }.is_err() { return false; }
    let busy_modes = GUI_INMENUMODE.0 | GUI_INMOVESIZE.0 | GUI_POPUPMENUMODE.0 | GUI_SYSTEMMENUMODE.0;
    info.hwndActive.0 as usize == target.hwnd && info.hwndFocus.0 as usize == target.focus
        && info.hwndCapture.0.is_null() && info.hwndMenuOwner.0.is_null() && info.hwndMoveSize.0.is_null()
        && info.flags.0 & busy_modes == 0
        && [VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_LBUTTON, VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2]
            .into_iter().all(|key| unsafe { GetAsyncKeyState(i32::from(key.0)) } >= 0)
}

#[cfg(windows)]
fn observe_keyboard_target(hwnd: usize, process: u32, thread: u32) -> Option<ExternalKeyboardTarget> {
    use windows::Win32::{
        Foundation::{ERROR_SUCCESS, GetLastError, HWND, LPARAM, SetLastError, WPARAM},
        UI::Controls::EM_GETPASSWORDCHAR,
        UI::WindowsAndMessaging::{
            ES_PASSWORD, ES_READONLY, GA_ROOT, GUITHREADINFO, GWL_STYLE, GetAncestor,
            GetClassNameW, GetForegroundWindow, GetGUIThreadInfo, GetWindowLongPtrW,
            GetWindowThreadProcessId, IsWindow, IsWindowVisible, SendMessageTimeoutW,
            SMTO_ABORTIFHUNG, SMTO_BLOCK, SMTO_ERRORONEXIT,
        },
        UI::Input::KeyboardAndMouse::IsWindowEnabled,
    };
    let root = HWND(hwnd as *mut _);
    if hwnd == 0 || process == 0 || thread == 0 || process == std::process::id()
        || unsafe { GetForegroundWindow() } != root
    {
        return None;
    }
    let mut info = GUITHREADINFO { cbSize: std::mem::size_of::<GUITHREADINFO>() as u32, ..Default::default() };
    if unsafe { GetGUIThreadInfo(thread, &mut info) }.is_err()
        || info.hwndActive != root || info.hwndFocus.0.is_null()
    {
        return None;
    }
    let focus = info.hwndFocus;
    let exact = |window: HWND| {
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) == thread
            && pid == process && IsWindow(window).as_bool()
            && IsWindowVisible(window).as_bool() && IsWindowEnabled(window).as_bool() }
    };
    if !exact(root) || !exact(focus) || unsafe { GetAncestor(focus, GA_ROOT) } != root {
        return None;
    }
    let mut class = [0u16; 256];
    if unsafe { GetClassNameW(focus, &mut class) } != 4
        || class[..4] != [b'E' as u16, b'd' as u16, b'i' as u16, b't' as u16]
    {
        return None;
    }
    unsafe { SetLastError(ERROR_SUCCESS) };
    let style = unsafe { GetWindowLongPtrW(focus, GWL_STYLE) };
    if (style == 0 && unsafe { GetLastError() } != ERROR_SUCCESS)
        || style as u32 & (ES_PASSWORD | ES_READONLY) as u32 != 0
    {
        return None;
    }
    // A control can set a masking character after creation. Query the
    // standard Edit message with a timeout and no cross-process pointers.
    let mut mask = 0;
    let queried = unsafe { SendMessageTimeoutW(
        focus, EM_GETPASSWORDCHAR, WPARAM(0), LPARAM(0),
        SMTO_ABORTIFHUNG | SMTO_BLOCK | SMTO_ERRORONEXIT, 20, Some(&mut mask),
    ) };
    if queried.0 == 0 || mask != 0 || unsafe { GetForegroundWindow() } != root
        || unsafe { GetGUIThreadInfo(thread, &mut info) }.is_err()
        || info.hwndActive != root || info.hwndFocus != focus
    {
        return None;
    }
    Some(ExternalKeyboardTarget { hwnd, process, thread, focus: focus.0 as usize })
}

#[cfg(not(windows))]
fn observe_keyboard_target(_: usize, _: u32, _: u32) -> Option<ExternalKeyboardTarget> {
    None
}

pub enum ForegroundWindowObservation {
    External(ExternalForegroundWindow),
    Launcher,
    Unavailable,
}

/// Capture the actual external foreground window without searching z-order.
/// An unavailable title remains `None`; callers resolve it to empty template text.
pub fn capture_external_foreground_window() -> Option<ExternalForegroundWindow> {
    match observe_foreground_window() {
        ForegroundWindowObservation::External(window) => Some(window),
        ForegroundWindowObservation::Launcher | ForegroundWindowObservation::Unavailable => None,
    }
}

/// Capture a previously observed external window only while its native identity
/// still matches. Radial UI may own foreground focus when this is called.
pub fn capture_external_window_identity(
    hwnd: usize, process_id: u32, thread_id: u32,
) -> Option<ExternalForegroundWindow> {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId};
        if hwnd == 0 || process_id == 0 || process_id == std::process::id() || thread_id == 0 {
            return None;
        }
        let handle = HWND(hwnd as *mut std::ffi::c_void);
        let mut actual_process = 0;
        let actual_thread = unsafe { GetWindowThreadProcessId(handle, Some(&mut actual_process)) };
        if actual_process != process_id || actual_thread != thread_id { return None; }
        let length = unsafe { GetWindowTextLengthW(handle) }.max(0) as usize;
        let mut buffer = vec![0u16; length + 1];
        let read = unsafe { GetWindowTextW(handle, &mut buffer) }.max(0) as usize;
        let mut verified_process = 0;
        let verified_thread = unsafe { GetWindowThreadProcessId(handle, Some(&mut verified_process)) };
        if verified_process != process_id || verified_thread != thread_id { return None; }
        Some(ExternalForegroundWindow {
            hwnd: hwnd as isize, process_id, thread_id,
            title: (read > 0).then(|| String::from_utf16_lossy(&buffer[..read])),
        })
    }
    #[cfg(not(windows))]
    { let _ = (hwnd, process_id, thread_id); None }
}

pub fn observe_foreground_window() -> ForegroundWindowObservation {
    #[cfg(windows)]
    {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
        };

        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.0.is_null() {
            return ForegroundWindowObservation::Unavailable;
        }

        let mut process_id = 0;
        let thread_id = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut process_id)) };
        if process_id == 0 || thread_id == 0 {
            return ForegroundWindowObservation::Unavailable;
        }
        if process_id == std::process::id() {
            return ForegroundWindowObservation::Launcher;
        }

        let length = unsafe { GetWindowTextLengthW(hwnd) }.max(0) as usize;
        let title = if length == 0 {
            None
        } else {
            let mut title_buf = vec![0u16; length + 1];
            let read = unsafe { GetWindowTextW(hwnd, &mut title_buf) }.max(0) as usize;
            (read > 0).then(|| String::from_utf16_lossy(&title_buf[..read]))
        };
        ForegroundWindowObservation::External(ExternalForegroundWindow {
            hwnd: hwnd.0 as isize,
            process_id,
            thread_id,
            title,
        })
    }
    #[cfg(not(windows))]
    {
        ForegroundWindowObservation::Unavailable
    }
}

/// Resolve the user's previously active eligible application window while the launcher owns
/// foreground focus. The native implementation walks downward in z-order and excludes every
/// window owned by this process.
pub fn resolve_previous_active_window() -> Result<usize, String> {
    #[cfg(windows)]
    {
        resolve_with(&mut WindowsActiveWindowBackend)
    }
    #[cfg(not(windows))]
    {
        Err("Active-window resolution is available only on Windows".into())
    }
}

trait ActiveWindowBackend {
    fn foreground(&mut self) -> Option<usize>;
    fn next_in_z_order(&mut self, hwnd: usize) -> Option<usize>;
    fn is_eligible(&mut self, hwnd: usize) -> bool;
    fn process_id(&mut self, hwnd: usize) -> u32;
    fn current_process_id(&mut self) -> u32;
}

fn resolve_with(backend: &mut impl ActiveWindowBackend) -> Result<usize, String> {
    let mut candidate = backend.foreground();
    let own_pid = backend.current_process_id();
    for _ in 0..256 {
        let Some(hwnd) = candidate else { break };
        if backend.is_eligible(hwnd) && backend.process_id(hwnd) != own_pid {
            return Ok(hwnd);
        }
        candidate = backend.next_in_z_order(hwnd);
    }
    Err("No eligible non-launcher active window is available".into())
}

#[cfg(windows)]
struct WindowsActiveWindowBackend;

#[cfg(windows)]
impl ActiveWindowBackend for WindowsActiveWindowBackend {
    fn foreground(&mut self) -> Option<usize> {
        let hwnd = unsafe { windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow() };
        (!hwnd.0.is_null()).then_some(hwnd.0 as usize)
    }

    fn next_in_z_order(&mut self, hwnd: usize) -> Option<usize> {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{GW_HWNDNEXT, GetWindow};
        let next = unsafe { GetWindow(HWND(hwnd as *mut _), GW_HWNDNEXT) }.unwrap_or_default();
        (!next.0.is_null()).then_some(next.0 as usize)
    }

    fn is_eligible(&mut self, hwnd: usize) -> bool {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{GW_OWNER, GetWindow, IsWindowVisible};
        let hwnd = HWND(hwnd as *mut _);
        unsafe { IsWindowVisible(hwnd) }.as_bool()
            && unsafe { GetWindow(hwnd, GW_OWNER) }
                .unwrap_or_default()
                .0
                .is_null()
    }

    fn process_id(&mut self, hwnd: usize) -> u32 {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
        let mut pid = 0;
        unsafe { GetWindowThreadProcessId(HWND(hwnd as *mut _), Some(&mut pid)) };
        pid
    }

    fn current_process_id(&mut self) -> u32 {
        std::process::id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn captured_origin_requires_full_native_identity() {
        let origin = ExternalForegroundWindow { hwnd: 7, process_id: 11, thread_id: 13, title: None };
        assert!(origin.matches_identity(7, 11, 13));
        assert!(!origin.matches_identity(8, 11, 13));
        assert!(!origin.matches_identity(7, 12, 13));
        assert!(!origin.matches_identity(7, 11, 14));
    }

    #[test]
    fn pointer_requires_exact_focused_child_physical_client_and_idle_input() {
        let target = ExternalKeyboardTarget { hwnd: 7, process: 11, thread: 13, focus: 17 };
        let bounds = Some(PhysicalClientBounds { left: -20, top: 30, right: 10, bottom: 50 });
        assert!(pointer_matches(target, Some(target), 17, bounds, true, -20, 30));
        assert!(pointer_matches(target, Some(target), 17, bounds, true, 9, 49));
        for (x, y) in [(-21, 30), (10, 30), (-20, 29), (-20, 50)] {
            assert!(!pointer_matches(target, Some(target), 17, bounds, true, x, y));
        }
        assert!(!pointer_matches(target, None, 17, bounds, true, 0, 40));
        for changed in [
            ExternalKeyboardTarget { hwnd: 8, ..target },
            ExternalKeyboardTarget { process: 12, ..target },
            ExternalKeyboardTarget { thread: 14, ..target },
            ExternalKeyboardTarget { focus: 18, ..target },
        ] {
            assert!(!pointer_matches(target, Some(changed), 17, bounds, true, 0, 40));
        }
        assert!(!pointer_matches(target, Some(target), 7, bounds, true, 0, 40));
        assert!(!pointer_matches(target, Some(target), 17, None, true, 0, 40));
        assert!(!pointer_matches(target, Some(target), 17, bounds, false, 0, 40));
        let root_edit = ExternalKeyboardTarget { focus: 7, ..target };
        assert!(!pointer_matches(root_edit, Some(root_edit), 7, bounds, true, 0, 40));
    }

    struct FakeBackend {
        foreground: Option<usize>,
        next: HashMap<usize, usize>,
        eligible: HashSet<usize>,
        pids: HashMap<usize, u32>,
        own_pid: u32,
    }

    impl ActiveWindowBackend for FakeBackend {
        fn foreground(&mut self) -> Option<usize> {
            self.foreground
        }
        fn next_in_z_order(&mut self, hwnd: usize) -> Option<usize> {
            self.next.get(&hwnd).copied()
        }
        fn is_eligible(&mut self, hwnd: usize) -> bool {
            self.eligible.contains(&hwnd)
        }
        fn process_id(&mut self, hwnd: usize) -> u32 {
            self.pids[&hwnd]
        }
        fn current_process_id(&mut self) -> u32 {
            self.own_pid
        }
    }

    #[test]
    fn foreground_external_window_is_used_directly() {
        let mut backend = FakeBackend {
            foreground: Some(7),
            next: HashMap::new(),
            eligible: HashSet::from([7]),
            pids: HashMap::from([(7, 20)]),
            own_pid: 10,
        };
        assert_eq!(resolve_with(&mut backend).unwrap(), 7);
    }

    #[test]
    fn launcher_foreground_falls_back_deterministically_in_z_order() {
        let mut backend = FakeBackend {
            foreground: Some(1),
            next: HashMap::from([(1, 2), (2, 3)]),
            eligible: HashSet::from([1, 3]),
            pids: HashMap::from([(1, 10), (2, 30), (3, 40)]),
            own_pid: 10,
        };
        assert_eq!(resolve_with(&mut backend).unwrap(), 3);
    }

    #[test]
    fn own_process_is_never_selected() {
        let mut backend = FakeBackend {
            foreground: Some(1),
            next: HashMap::new(),
            eligible: HashSet::from([1]),
            pids: HashMap::from([(1, 10)]),
            own_pid: 10,
        };
        assert!(resolve_with(&mut backend).is_err());
    }
}
