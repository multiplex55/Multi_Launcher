//! Production input synthesis. This is intentionally independent of legacy `actions::keys`.
use super::{
    DiagnosticKind, ExecResult, ExecutionDiagnostic, InputBackend, MkKey, MkMouseButton,
    MkMouseScrollAxis, MkPoint, MkTextMode, MkTextPayload, windows_key_metadata,
};
use std::{sync::Arc, time::{Duration, Instant}};

/// Stable marker used to identify (and ignore while recording) mkmacro input.
pub const MKMACRO_EXTRA_INFO: usize = 0x4D4B_4D41_4352_4F01;
pub const KEYEVENTF_EXTENDEDKEY_: u32 = 0x0001;
pub const KEYEVENTF_KEYUP_: u32 = 0x0002;
pub const KEYEVENTF_UNICODE_: u32 = 0x0004;
pub const KEYEVENTF_SCANCODE_: u32 = 0x0008;
pub const MOUSEEVENTF_MOVE_: u32 = 0x0001;
pub const MOUSEEVENTF_LEFTDOWN_: u32 = 0x0002;
pub const MOUSEEVENTF_LEFTUP_: u32 = 0x0004;
pub const MOUSEEVENTF_RIGHTDOWN_: u32 = 0x0008;
pub const MOUSEEVENTF_RIGHTUP_: u32 = 0x0010;
pub const MOUSEEVENTF_MIDDLEDOWN_: u32 = 0x0020;
pub const MOUSEEVENTF_MIDDLEUP_: u32 = 0x0040;
pub const MOUSEEVENTF_XDOWN_: u32 = 0x0080;
pub const MOUSEEVENTF_XUP_: u32 = 0x0100;
pub const MOUSEEVENTF_WHEEL_: u32 = 0x0800;
pub const MOUSEEVENTF_HWHEEL_: u32 = 0x1000;
pub const MOUSEEVENTF_VIRTUALDESK_: u32 = 0x4000;
pub const MOUSEEVENTF_ABSOLUTE_: u32 = 0x8000;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawInputEvent {
    Keyboard {
        vk: u16,
        scan: u16,
        flags: u32,
        extra: usize,
    },
    Mouse {
        dx: i32,
        dy: i32,
        data: u32,
        flags: u32,
        extra: usize,
    },
}
pub trait InputSink: Send + Sync {
    fn send(&self, events: &[RawInputEvent]) -> Result<usize, String>;
}
fn rejected(wanted: usize, sent: usize, detail: impl Into<String>) -> ExecutionDiagnostic {
    ExecutionDiagnostic::new(
        DiagnosticKind::InputRejected,
        format!(
            "SendInput accepted {sent} of {wanted} event(s): {}{}",
            if sent == 0 {
                " likely integrity/UIPI restrictions; "
            } else {
                ""
            },
            detail.into()
        ),
    )
    .context("requested", wanted.to_string())
    .context("sent", sent.to_string())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CleanupReport {
    Ignore,
    Include,
}
#[derive(Clone)]
pub struct Win32InputBackend<S = SystemInputSink> {
    sink: S,
}
/// Deliberate capability required to construct the backend that can affect the
/// user's real desktop. Tests should instead use `FakeBackend` or `with_sink`.
/// Keeping this token out of `Default` prevents an acceptance harness from
/// accidentally turning a harmless fixture into live `SendInput` calls.
#[derive(Debug, Clone, Copy)]
pub struct LiveInputOptIn(());
impl LiveInputOptIn {
    /// Explicitly opts into destructive, production input synthesis.
    pub fn production() -> Self {
        Self(())
    }
}
impl Win32InputBackend<SystemInputSink> {
    pub fn system(_: LiveInputOptIn) -> Self {
        Self {
            sink: SystemInputSink(()),
        }
    }
}
impl<S> Win32InputBackend<S> {
    pub fn with_sink(sink: S) -> Self {
        Self { sink }
    }
}
impl<S: InputSink> Win32InputBackend<S> {
    fn emit(&self, e: &[RawInputEvent]) -> ExecResult {
        let n = self.sink.send(e).map_err(|x| rejected(e.len(), 0, x))?;
        if n != e.len() {
            Err(rejected(e.len(), n, "the operating system rejected input"))
        } else {
            Ok(())
        }
    }
    fn key_event(&self, key: &MkKey, up: bool) -> ExecResult {
        self.emit(&[keyboard_event(key, up)?])
    }
    fn checked_tap(&self, key: &MkKey) -> ExecResult {
        self.emit_pairs(&[keyboard_event(key, false)?, keyboard_event(key, true)?],
            "the operating system rejected the key tap", CleanupReport::Include)
    }
    pub fn unicode_text(&self, text: &str) -> ExecResult {
        self.unicode_text_with_cleanup(text, CleanupReport::Ignore)
    }
    fn unicode_text_with_cleanup(&self, text: &str, report: CleanupReport) -> ExecResult {
        let mut e = Vec::new();
        for unit in text.encode_utf16() {
            e.push(RawInputEvent::Keyboard {
                vk: 0,
                scan: unit,
                flags: KEYEVENTF_UNICODE_,
                extra: MKMACRO_EXTRA_INFO,
            });
            e.push(RawInputEvent::Keyboard {
                vk: 0,
                scan: unit,
                flags: KEYEVENTF_UNICODE_ | KEYEVENTF_KEYUP_,
                extra: MKMACRO_EXTRA_INFO,
            });
        }
        self.emit_pairs(&e, "the operating system rejected Unicode input", report)
    }
    fn emit_pairs(&self, e: &[RawInputEvent], reason: &str, report: CleanupReport) -> ExecResult {
        let sent = self.sink.send(e).map_err(|error| rejected(e.len(), 0, error))?;
        if sent == e.len() { return Ok(()); }
        // A partial prefix owns only the unmatched down from the last pair.
        let mut error = rejected(e.len(), sent, reason);
        if sent < e.len() && sent % 2 == 1
            && let RawInputEvent::Keyboard { vk, scan, flags, extra } = e[sent - 1]
        {
            let release = self.sink.send(&[RawInputEvent::Keyboard { vk, scan, flags: flags | KEYEVENTF_KEYUP_, extra }]);
            if report == CleanupReport::Include && !matches!(release, Ok(1)) {
                let detail = match release {
                    Ok(count) => format!("SendInput accepted {count} of 1 cleanup event(s)"),
                    Err(detail) => detail,
                };
                let key = if flags & KEYEVENTF_UNICODE_ != 0 { "Unicode key packet" } else { "key" };
                error.message.push_str(if flags & KEYEVENTF_UNICODE_ != 0 {
                    " Cleanup failed to release the Unicode key packet."
                } else {
                    " Cleanup failed to release the key. Release it before continuing."
                });
                error = error.context("unreleased_keys", key).context("cleanup_error", detail);
            }
        }
        Err(error)
    }
    pub fn key_press(&self, key: &MkKey) -> ExecResult {
        self.key_event(key, false)?;
        self.key_event(key, true)
    }
    pub fn chord(&self, keys: &[MkKey]) -> ExecResult {
        let mut down: Vec<&MkKey> = Vec::new();
        for key in keys {
            if let Err(primary) = self.key_event(key, false) {
                for owned in down.iter().rev() {
                    let _ = self.key_event(owned, true);
                }
                return Err(primary);
            }
            down.push(key);
        }
        let mut primary = None;
        for key in down.into_iter().rev() {
            if let Err(e) = self.key_event(key, true)
                && primary.is_none()
            {
                primary = Some(e);
            }
        }
        primary.map_or(Ok(()), Err)
    }
    pub fn horizontal_scroll(&self, delta: i32) -> ExecResult {
        self.mouse(0, 0, delta as u32, MOUSEEVENTF_HWHEEL_)
    }
    fn mouse(&self, dx: i32, dy: i32, data: u32, flags: u32) -> ExecResult {
        self.emit(&[RawInputEvent::Mouse {
            dx,
            dy,
            data,
            flags,
            extra: MKMACRO_EXTRA_INFO,
        }])
    }
}

fn keyboard_event(key: &MkKey, up: bool) -> ExecResult<RawInputEvent> {
    let metadata = windows_key_metadata(key).ok_or_else(|| {
        ExecutionDiagnostic::new(DiagnosticKind::InvalidTarget, "key has no Windows virtual-key representation")
    })?;
    let (vk, scan, extended) = (metadata.virtual_key, metadata.scan_code, metadata.extended);
    let mut flags = if up { KEYEVENTF_KEYUP_ } else { 0 };
    if scan != 0 {
        flags |= KEYEVENTF_SCANCODE_;
    }
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY_;
    }
    Ok(RawInputEvent::Keyboard { vk, scan, flags, extra: MKMACRO_EXTRA_INFO })
}

pub(crate) fn checked_tap_key(key: &MkKey) -> Option<u16> {
    if matches!(key, MkKey::RawVirtualKey { .. }) { return None; }
    let vk = windows_key_metadata(key)?.virtual_key;
    // Restrict taps to editing, navigation and printable keys. Shell, media,
    // modifier, and function keys have effects outside the focused editor.
    matches!(vk, 0x08 | 0x0D | 0x20..=0x28 | 0x2D..=0x2E | 0x30..=0x39
        | 0x41..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2)
        .then_some(vk)
}

pub(crate) type KeyboardRunGuard = Arc<dyn Fn() -> bool + Send + Sync>;

mod checked_chord;
pub(crate) use checked_chord::shift_navigation;
mod checked_pointer;
pub(crate) use checked_pointer::{CheckedPointerInput, PointerMode};

pub(crate) struct CheckedKeyboardInput<S = SystemInputSink> {
    backend: Win32InputBackend<S>,
    current: KeyboardRunGuard,
    control: Arc<super::RunControl>,
    keys_clear: fn(Option<u16>) -> bool,
    chord_key_down: fn(u16) -> bool,
}

impl CheckedKeyboardInput {
    pub(crate) fn system(current: KeyboardRunGuard, control: Arc<super::RunControl>) -> Self {
        Self {
            backend: Win32InputBackend::system(LiveInputOptIn::production()),
            current,
            control,
            keys_clear: keyboard_keys_clear,
            chord_key_down: checked_chord::system_key_down,
        }
    }
}

impl<S: InputSink> CheckedKeyboardInput<S> {
    #[cfg(test)]
    pub(crate) fn with_test_sink(sink: S, current: KeyboardRunGuard, control: Arc<super::RunControl>) -> Self {
        Self { backend: Win32InputBackend::with_sink(sink), current, control, keys_clear: |_| true, chord_key_down: |_| false }
    }

    fn checked_tap(&self, key: &MkKey) -> ExecResult<u16> {
        let Some(vk) = checked_tap_key(key) else { return unsupported_checked_input(); };
        self.check_submission(Some(vk))?;
        self.backend.checked_tap(key)?;
        Ok(vk)
    }

    fn check_submission(&self, key: Option<u16>) -> ExecResult {
        self.check_submission_with(|| (self.keys_clear)(key))
    }

    fn check_submission_with(&self, keys_clear: impl Fn() -> bool) -> ExecResult {
        loop {
            self.control.checkpoint()?;
            let Some(generation) = self.control.uninterrupted_generation() else {
                if self.control.is_active() && !self.control.is_stopped() { continue; }
                return Err(ExecutionDiagnostic::new(DiagnosticKind::Cancelled, "Keyboard playback stopped."));
            };
            if !(self.current)() {
                return Err(ExecutionDiagnostic::new(DiagnosticKind::InvalidTarget, "The macro keyboard target changed."));
            }
            if !keys_clear() {
                return Err(ExecutionDiagnostic::new(DiagnosticKind::InputRejected, "Release the held keys and run the macro again."));
            }
            // A pause can span the native focus probe. Always recheck the
            // destination and physical keys after resuming.
            if self.control.uninterrupted_generation() == Some(generation) {
                return Ok(());
            }
        }
    }
}

fn keyboard_keys_clear(key: Option<u16>) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
        [0x01, 0x02, 0x04, 0x05, 0x06, 0x10, 0x11, 0x12, 0x1B, 0x5B, 0x5C].into_iter().chain(key)
            .all(|vk| unsafe { GetAsyncKeyState(i32::from(vk)) } >= 0)
    }
    #[cfg(not(windows))]
    { let _ = key; false }
}

fn unsupported_checked_input<T>() -> ExecResult<T> {
    Err(ExecutionDiagnostic::new(DiagnosticKind::InvalidPlan, "This action is outside checked keyboard playback."))
}

impl<S: InputSink> InputBackend for CheckedKeyboardInput<S> {
    fn key_down(&self, _: &MkKey) -> ExecResult { unsupported_checked_input() }
    fn key_up(&self, _: &MkKey) -> ExecResult { unsupported_checked_input() }
    fn button_down(&self, _: MkMouseButton) -> ExecResult { unsupported_checked_input() }
    fn button_up(&self, _: MkMouseButton) -> ExecResult { unsupported_checked_input() }
    fn move_mouse(&self, _: MkPoint) -> ExecResult { unsupported_checked_input() }
    fn cursor_position(&self) -> ExecResult<MkPoint> { unsupported_checked_input() }
    fn scroll(&self, _: MkMouseScrollAxis, _: i32) -> ExecResult { unsupported_checked_input() }

    fn paired_key_press(&self, key: &MkKey) -> Option<ExecResult> {
        Some(self.checked_tap(key).map(drop))
    }

    fn paired_hotkey(&self, keys: &[MkKey]) -> Option<ExecResult> {
        Some(self.checked_shift_navigation(keys))
    }

    fn paired_step_down(&self, key: &MkKey) -> Option<ExecResult<u16>> {
        Some(self.checked_tap(key))
    }

    fn text(&self, payload: &MkTextPayload) -> ExecResult {
        if payload.mode != MkTextMode::Type { return unsupported_checked_input(); }
        for letter in payload.text.chars() {
            self.check_submission(None)?;
            self.backend.unicode_text_with_cleanup(letter.encode_utf8(&mut [0; 4]), CleanupReport::Include)?;
        }
        Ok(())
    }
}
impl<S: InputSink> InputBackend for Win32InputBackend<S> {
    fn escape_pressed(&self) -> bool {
        #[cfg(windows)]
        unsafe {
            unsafe extern "system" {
                fn GetAsyncKeyState(v_key: i32) -> i16;
            }
            GetAsyncKeyState(0x1B) < 0
        }
        #[cfg(not(windows))]
        false
    }
    fn key_down(&self, k: &MkKey) -> ExecResult {
        self.key_event(k, false)
    }
    fn key_up(&self, k: &MkKey) -> ExecResult {
        self.key_event(k, true)
    }
    fn button_down(&self, b: MkMouseButton) -> ExecResult {
        let (f, d) = button(b, false);
        self.mouse(0, 0, d, f)
    }
    fn button_up(&self, b: MkMouseButton) -> ExecResult {
        let (f, d) = button(b, true);
        self.mouse(0, 0, d, f)
    }
    fn move_mouse(&self, p: MkPoint) -> ExecResult {
        let (x, y) = super::normalize_absolute(p, system_virtual_desktop()?)?;
        self.mouse(
            x,
            y,
            0,
            MOUSEEVENTF_MOVE_ | MOUSEEVENTF_ABSOLUTE_ | MOUSEEVENTF_VIRTUALDESK_,
        )
    }
    fn cursor_position(&self) -> ExecResult<MkPoint> {
        cursor_position()
    }
    fn scroll(&self, axis: MkMouseScrollAxis, d: i32) -> ExecResult {
        // Casting retains the signed two's-complement bit pattern required in mouseData.
        match axis {
            MkMouseScrollAxis::Vertical => self.mouse(0, 0, d as u32, MOUSEEVENTF_WHEEL_),
            MkMouseScrollAxis::Horizontal => self.horizontal_scroll(d),
        }
    }
    fn text(&self, p: &MkTextPayload) -> ExecResult {
        match p.mode {
            MkTextMode::Type => self.unicode_text(&p.text),
            MkTextMode::Paste => Err(ExecutionDiagnostic::new(
                DiagnosticKind::InvalidPlan,
                "paste must be coordinated by the executor",
            )),
        }
    }
}
#[cfg(windows)]
fn cursor_position() -> ExecResult<MkPoint> {
    use windows::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
    let mut point = POINT::default();
    unsafe { GetCursorPos(&mut point) }.map_err(|e| {
        ExecutionDiagnostic::new(DiagnosticKind::Backend, format!("GetCursorPos failed: {e}"))
    })?;
    Ok(MkPoint {
        x: point.x,
        y: point.y,
    })
}
#[cfg(not(windows))]
fn cursor_position() -> ExecResult<MkPoint> {
    Err(ExecutionDiagnostic::new(
        DiagnosticKind::UnsupportedOperation,
        "GetCursorPos is available only on Windows",
    ))
}

#[cfg(windows)]
fn system_virtual_desktop() -> ExecResult<super::VirtualDesktop> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN,
        SM_YVIRTUALSCREEN,
    };
    Ok(super::VirtualDesktop {
        x: unsafe { GetSystemMetrics(SM_XVIRTUALSCREEN) },
        y: unsafe { GetSystemMetrics(SM_YVIRTUALSCREEN) },
        width: unsafe { GetSystemMetrics(SM_CXVIRTUALSCREEN) },
        height: unsafe { GetSystemMetrics(SM_CYVIRTUALSCREEN) },
    })
}
#[cfg(not(windows))]
fn system_virtual_desktop() -> ExecResult<super::VirtualDesktop> {
    Ok(super::VirtualDesktop {
        x: 0,
        y: 0,
        width: 65_536,
        height: 65_536,
    })
}
fn button(b: MkMouseButton, up: bool) -> (u32, u32) {
    match (b, up) {
        (MkMouseButton::Left, false) => (MOUSEEVENTF_LEFTDOWN_, 0),
        (MkMouseButton::Left, true) => (MOUSEEVENTF_LEFTUP_, 0),
        (MkMouseButton::Right, false) => (MOUSEEVENTF_RIGHTDOWN_, 0),
        (MkMouseButton::Right, true) => (MOUSEEVENTF_RIGHTUP_, 0),
        (MkMouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEDOWN_, 0),
        (MkMouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEUP_, 0),
        (MkMouseButton::X1, false) => (MOUSEEVENTF_XDOWN_, 1),
        (MkMouseButton::X1, true) => (MOUSEEVENTF_XUP_, 1),
        (MkMouseButton::X2, false) => (MOUSEEVENTF_XDOWN_, 2),
        (MkMouseButton::X2, true) => (MOUSEEVENTF_XUP_, 2),
    }
}

/// Time-based movement capped at 120 updates/second. Cancellation is checked
/// before every update; the number of events depends on time, not pixel count.
pub fn smooth_move<B: InputBackend + ?Sized>(
    backend: &B,
    control: &super::RunControl,
    from: MkPoint,
    to: MkPoint,
    duration: Duration,
) -> ExecResult {
    if duration.is_zero() {
        return backend.move_mouse(to);
    }
    let started = Instant::now();
    let tick = Duration::from_micros(8_333);
    loop {
        control.checkpoint()?;
        let elapsed = started.elapsed();
        let t = (elapsed.as_secs_f64() / duration.as_secs_f64()).min(1.0);
        backend.move_mouse(MkPoint {
            x: (from.x as f64 + (to.x - from.x) as f64 * t).round() as i32,
            y: (from.y as f64 + (to.y - from.y) as f64 * t).round() as i32,
        })?;
        if t >= 1.0 {
            return Ok(());
        }
        control.wait(tick.min(duration.saturating_sub(elapsed)))?;
    }
}

/// Holds a button during smooth movement and always attempts release. A release
/// failure is returned only when it is the primary error, so it cannot hide a
/// movement/cancellation error.
pub fn drag(
    backend: &dyn InputBackend,
    control: &super::RunControl,
    button: MkMouseButton,
    from: MkPoint,
    to: MkPoint,
    duration: Duration,
) -> ExecResult {
    backend.move_mouse(from)?;
    if let Some(result) = backend.paired_mouse_drag(from, to, button.clone(), duration) {
        return result;
    }
    backend.button_down(button.clone())?;
    let primary = smooth_move(backend, control, from, to, duration);
    let release = backend.button_up(button);
    match (primary, release) {
        (Err(e), _) => Err(e),
        (Ok(()), result) => result,
    }
}
#[derive(Clone, Copy)]
pub struct SystemInputSink(());
#[cfg(not(windows))]
impl InputSink for SystemInputSink {
    fn send(&self, _: &[RawInputEvent]) -> Result<usize, String> {
        Err("SendInput is available only on Windows".into())
    }
}
#[cfg(windows)]
impl InputSink for SystemInputSink {
    fn send(&self, events: &[RawInputEvent]) -> Result<usize, String> {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let native: Vec<INPUT> = events
            .iter()
            .map(|e| match *e {
                RawInputEvent::Keyboard {
                    vk,
                    scan,
                    flags,
                    extra,
                } => INPUT {
                    r#type: INPUT_KEYBOARD,
                    Anonymous: INPUT_0 {
                        ki: KEYBDINPUT {
                            wVk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY(vk),
                            wScan: scan,
                            dwFlags: KEYBD_EVENT_FLAGS(flags),
                            time: 0,
                            dwExtraInfo: extra,
                        },
                    },
                },
                RawInputEvent::Mouse {
                    dx,
                    dy,
                    data,
                    flags,
                    extra,
                } => INPUT {
                    r#type: INPUT_MOUSE,
                    Anonymous: INPUT_0 {
                        mi: MOUSEINPUT {
                            dx,
                            dy,
                            mouseData: data,
                            dwFlags: MOUSE_EVENT_FLAGS(flags),
                            time: 0,
                            dwExtraInfo: extra,
                        },
                    },
                },
            })
            .collect();
        let n = unsafe { SendInput(&native, std::mem::size_of::<INPUT>() as i32) } as usize;
        if n == 0 {
            Err(windows::core::Error::from_win32().to_string())
        } else {
            Ok(n)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    #[derive(Default)]
    struct Sink(Mutex<Vec<RawInputEvent>>);
    impl InputSink for &Sink {
        fn send(&self, e: &[RawInputEvent]) -> Result<usize, String> {
            self.0.lock().unwrap().extend_from_slice(e);
            Ok(e.len())
        }
    }
    struct FailingSink {
        events: Mutex<Vec<RawInputEvent>>,
        fail_call: usize,
        calls: Mutex<usize>,
    }
    #[derive(Default)]
    struct PartialUnicodeSink {
        calls: Mutex<Vec<Vec<RawInputEvent>>>,
    }
    impl InputSink for &PartialUnicodeSink {
        fn send(&self, events: &[RawInputEvent]) -> Result<usize, String> {
            let mut calls = self.calls.lock().unwrap();
            calls.push(events.to_vec());
            Ok(if calls.len() == 1 { 1 } else { events.len() })
        }
    }
    struct ScriptedSink {
        calls: Mutex<Vec<Vec<RawInputEvent>>>,
        results: Mutex<std::collections::VecDeque<Result<usize, String>>>,
    }
    impl ScriptedSink {
        fn new(results: Vec<Result<usize, String>>) -> Self {
            Self { calls: Mutex::new(Vec::new()), results: Mutex::new(results.into()) }
        }
    }
    impl InputSink for &ScriptedSink {
        fn send(&self, events: &[RawInputEvent]) -> Result<usize, String> {
            self.calls.lock().unwrap().push(events.to_vec());
            self.results.lock().unwrap().pop_front().expect("unexpected input submission")
        }
    }
    impl InputSink for &FailingSink {
        fn send(&self, events: &[RawInputEvent]) -> Result<usize, String> {
            let mut calls = self.calls.lock().unwrap();
            *calls += 1;
            self.events.lock().unwrap().extend_from_slice(events);
            if *calls == self.fail_call {
                Err("synthetic rejection".into())
            } else {
                Ok(events.len())
            }
        }
    }
    #[test]
    fn unicode_surrogates_have_down_up() {
        let s = Sink::default();
        Win32InputBackend::with_sink(&s).unicode_text("😀").unwrap();
        let e = s.0.lock().unwrap();
        assert_eq!(e.len(), 4);
        assert!(e.iter().all(|x| match x {
            RawInputEvent::Keyboard { extra, .. } => *extra == MKMACRO_EXTRA_INFO,
            _ => false,
        }));
    }
    #[test]
    fn odd_unicode_partial_acceptance_releases_the_owned_packet() {
        let sink = PartialUnicodeSink::default();
        let error = Win32InputBackend::with_sink(&sink)
            .unicode_text("A")
            .unwrap_err();
        assert_eq!(error.kind, DiagnosticKind::InputRejected);
        let calls = sink.calls.lock().unwrap();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].len(), 2);
        assert!(matches!(
            calls[0][0],
            RawInputEvent::Keyboard {
                vk: 0,
                scan: 0x41,
                flags: KEYEVENTF_UNICODE_,
                extra: MKMACRO_EXTRA_INFO,
            }
        ));
        assert_eq!(
            calls[1],
            vec![RawInputEvent::Keyboard {
                vk: 0,
                scan: 0x41,
                flags: KEYEVENTF_UNICODE_ | KEYEVENTF_KEYUP_,
                extra: MKMACRO_EXTRA_INFO,
            }]
        );
    }

    #[test]
    fn checked_keyboard_revalidates_after_pause_during_target_probe() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let sink = Sink::default();
        let control = Arc::new(super::super::RunControl::default());
        control.reset();
        let probe = control.clone();
        let first = AtomicBool::new(true);
        let current = Arc::new(move || {
            if !first.swap(false, Ordering::SeqCst) { return false; }
            probe.pause();
            probe.resume();
            true
        });
        let input = CheckedKeyboardInput::with_test_sink(&sink, current, control);
        let error = input.paired_key_press(&MkKey::Left).unwrap().unwrap_err();
        assert_eq!(error.kind, DiagnosticKind::InvalidTarget);
        assert!(sink.0.lock().unwrap().is_empty());
    }

    #[test]
    fn checked_keyboard_stops_typing_on_focus_drift_and_rejects_held_keys() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let sink = Sink::default();
        let samples = Arc::new(AtomicUsize::new(0));
        let current = samples.clone();
        let input = CheckedKeyboardInput {
            backend: Win32InputBackend::with_sink(&sink),
            current: Arc::new(move || current.fetch_add(1, Ordering::SeqCst) == 0),
            control: Arc::new(super::super::RunControl::default()),
            keys_clear: |_| true,
            chord_key_down: |_| false,
        };
        input.control.reset();
        let error = input.text(&MkTextPayload { text: "A😀".into(), mode: MkTextMode::Type }).unwrap_err();
        assert_eq!(error.kind, DiagnosticKind::InvalidTarget);
        assert_eq!(sink.0.lock().unwrap().len(), 2);

        let input = CheckedKeyboardInput {
            current: Arc::new(|| true), keys_clear: |_| false, ..input
        };
        let error = input.paired_key_press(&MkKey::Character("A".into())).unwrap().unwrap_err();
        assert_eq!(error.kind, DiagnosticKind::InputRejected);
        assert_eq!(sink.0.lock().unwrap().len(), 2);
    }

    #[test]
    fn checked_keyboard_partial_tap_releases_only_its_accepted_down() {
        let sink = PartialUnicodeSink::default();
        let control = Arc::new(super::super::RunControl::default());
        control.reset();
        let input = CheckedKeyboardInput {
            backend: Win32InputBackend::with_sink(&sink),
            current: Arc::new(|| true),
            control: control.clone(),
            keys_clear: |_| true,
            chord_key_down: |_| false,
        };
        let key = MkKey::Character("A".into());
        let error = input.paired_key_press(&key).unwrap().unwrap_err();
        assert_eq!(error.kind, DiagnosticKind::InputRejected);
        assert_eq!(*sink.calls.lock().unwrap(), vec![
            vec![keyboard_event(&key, false).unwrap(), keyboard_event(&key, true).unwrap()],
            vec![keyboard_event(&key, true).unwrap()],
        ]);
        control.stop();
        assert_eq!(input.paired_key_press(&key).unwrap().unwrap_err().kind, DiagnosticKind::Cancelled);
        assert_eq!(sink.calls.lock().unwrap().len(), 2);
    }

    #[test]
    fn checked_pairs_report_failed_compensation_without_changing_primary_or_retrying() {
        let key = MkKey::Character("A".into());
        let tap_events = vec![keyboard_event(&key, false).unwrap(), keyboard_event(&key, true).unwrap()];
        let unicode_events: Vec<_> = "😀".encode_utf16().flat_map(|scan| [
            RawInputEvent::Keyboard { vk: 0, scan, flags: KEYEVENTF_UNICODE_, extra: MKMACRO_EXTRA_INFO },
            RawInputEvent::Keyboard { vk: 0, scan, flags: KEYEVENTF_UNICODE_ | KEYEVENTF_KEYUP_, extra: MKMACRO_EXTRA_INFO },
        ]).collect();
        for (unicode, events, sent, reason, label) in [
            (false, tap_events, 1, "the operating system rejected the key tap", "key"),
            (true, unicode_events, 3, "the operating system rejected Unicode input", "Unicode key packet"),
        ] {
            for release in [Ok(1), Ok(0), Err("fixture cleanup failure".to_owned())] {
                let release_succeeded = release == Ok(1);
                let sink = ScriptedSink::new(vec![Ok(sent), release]);
                let control = Arc::new(super::super::RunControl::default());
                control.reset();
                let input = CheckedKeyboardInput::with_test_sink(&sink, Arc::new(|| true), control);
                let error = if unicode {
                    input.text(&MkTextPayload { text: "😀".into(), mode: MkTextMode::Type }).unwrap_err()
                } else {
                    input.paired_key_press(&key).unwrap().unwrap_err()
                };
                let primary = rejected(events.len(), sent, reason);
                assert_eq!(error.kind, primary.kind);
                assert!(error.message.starts_with(&primary.message));
                assert_eq!(error.context["requested"], events.len().to_string());
                assert_eq!(error.context["sent"], sent.to_string());
                if release_succeeded {
                    assert_eq!(error, primary);
                } else {
                    assert_eq!(error.context["unreleased_keys"], label);
                    assert!(error.context.contains_key("cleanup_error"));
                    assert!(error.message.contains("Cleanup failed"));
                    if unicode { assert!(!error.message.contains("Release it before continuing")); }
                }
                let RawInputEvent::Keyboard { vk, scan, flags, extra } = events[sent - 1] else { unreachable!() };
                assert_eq!(*sink.calls.lock().unwrap(), vec![events.clone(), vec![RawInputEvent::Keyboard {
                    vk, scan, flags: flags | KEYEVENTF_KEYUP_, extra,
                }]]);
            }
        }
    }

    #[test]
    fn checked_pairs_do_not_compensate_unaccepted_or_complete_submissions() {
        for unicode in [false, true] {
            let count = if unicode { 4 } else { 2 };
            for result in [Ok(0), Err("fixture primary failure".to_owned()), Ok(count)] {
                let success = result == Ok(count);
                let sink = ScriptedSink::new(vec![result]);
                let control = Arc::new(super::super::RunControl::default());
                control.reset();
                let input = CheckedKeyboardInput::with_test_sink(&sink, Arc::new(|| true), control);
                let result = if unicode {
                    input.text(&MkTextPayload { text: "😀".into(), mode: MkTextMode::Type })
                } else {
                    input.paired_key_press(&MkKey::Left).unwrap()
                };
                assert_eq!(result.is_ok(), success);
                assert_eq!(sink.calls.lock().unwrap().len(), 1);
            }
        }
    }

    #[test]
    fn standard_unicode_input_keeps_its_existing_cleanup_diagnostic() {
        let sink = ScriptedSink::new(vec![Ok(1), Err("fixture cleanup failure".into())]);
        let error = Win32InputBackend::with_sink(&sink).unicode_text("A").unwrap_err();
        assert_eq!(error, rejected(2, 1, "the operating system rejected Unicode input"));
        assert_eq!(sink.calls.lock().unwrap().len(), 2);
    }
    #[test]
    fn x2_data_and_flags() {
        let s = Sink::default();
        let b = Win32InputBackend::with_sink(&s);
        b.button_down(MkMouseButton::X2).unwrap();
        assert!(matches!(
            s.0.lock().unwrap()[0],
            RawInputEvent::Mouse {
                data: 2,
                flags: MOUSEEVENTF_XDOWN_,
                ..
            }
        ));
    }
    #[test]
    fn scroll_axis_selects_flag_and_preserves_signed_data_bits() {
        let s = Sink::default();
        let b = Win32InputBackend::with_sink(&s);
        b.scroll(MkMouseScrollAxis::Vertical, -120).unwrap();
        b.scroll(MkMouseScrollAxis::Horizontal, 37).unwrap();
        let events = s.0.lock().unwrap();
        assert!(matches!(events[0], RawInputEvent::Mouse {
            data, flags: MOUSEEVENTF_WHEEL_, ..
        } if data == (-120_i32) as u32));
        assert!(matches!(
            events[1],
            RawInputEvent::Mouse {
                data: 37,
                flags: MOUSEEVENTF_HWHEEL_,
                ..
            }
        ));
    }

    #[test]
    fn ordered_chord_presses_in_order_and_releases_in_reverse() {
        let sink = Sink::default();
        Win32InputBackend::with_sink(&sink)
            .chord(&[MkKey::Control, MkKey::Shift, MkKey::Character("S".into())])
            .unwrap();
        let events = sink.0.lock().unwrap();
        let compact = events
            .iter()
            .map(|event| match event {
                RawInputEvent::Keyboard { vk, flags, .. } => (*vk, flags & KEYEVENTF_KEYUP_ != 0),
                _ => panic!("unexpected mouse event"),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            compact,
            vec![
                (0x11, false),
                (0x10, false),
                (u16::from(b'S'), false),
                (u16::from(b'S'), true),
                (0x10, true),
                (0x11, true),
            ]
        );
    }

    #[test]
    fn partial_chord_failure_attempts_reverse_cleanup_of_owned_keys() {
        let sink = FailingSink {
            events: Mutex::new(Vec::new()),
            fail_call: 3,
            calls: Mutex::new(0),
        };
        let error = Win32InputBackend::with_sink(&sink)
            .chord(&[MkKey::Control, MkKey::Shift, MkKey::Character("S".into())])
            .unwrap_err();
        assert_eq!(error.kind, DiagnosticKind::InputRejected);
        let events = sink.events.lock().unwrap();
        let compact = events
            .iter()
            .map(|event| match event {
                RawInputEvent::Keyboard { vk, flags, .. } => (*vk, flags & KEYEVENTF_KEYUP_ != 0),
                _ => panic!("unexpected mouse event"),
            })
            .collect::<Vec<_>>();
        assert_eq!(
            compact,
            vec![
                (0x11, false),
                (0x10, false),
                (u16::from(b'S'), false),
                (0x10, true),
                (0x11, true),
            ]
        );
    }

    #[test]
    fn modifier_only_press_emits_a_balanced_fake_input_pair() {
        let sink = Sink::default();
        Win32InputBackend::with_sink(&sink)
            .key_press(&MkKey::RightControl)
            .unwrap();
        let events = sink.0.lock().unwrap();
        assert!(matches!(events.as_slice(), [
            RawInputEvent::Keyboard { vk: 0xA3, flags, .. },
            RawInputEvent::Keyboard { vk: 0xA3, flags: up_flags, .. },
        ] if flags & KEYEVENTF_EXTENDEDKEY_ != 0
            && flags & KEYEVENTF_KEYUP_ == 0
            && up_flags & KEYEVENTF_EXTENDEDKEY_ != 0
            && up_flags & KEYEVENTF_KEYUP_ != 0));
    }

    #[test]
    fn raw_virtual_key_preserves_scan_extended_and_marker_through_fake_sink() {
        let sink = Sink::default();
        let backend = Win32InputBackend::with_sink(&sink);
        let key = MkKey::RawVirtualKey {
            vk: 0xE8,
            scan_code: 0x56,
            extended: true,
        };
        backend.key_down(&key).unwrap();
        backend.key_up(&key).unwrap();
        let events = sink.0.lock().unwrap();
        assert_eq!(
            events.as_slice(),
            [
                RawInputEvent::Keyboard {
                    vk: 0xE8,
                    scan: 0x56,
                    flags: KEYEVENTF_SCANCODE_ | KEYEVENTF_EXTENDEDKEY_,
                    extra: MKMACRO_EXTRA_INFO,
                },
                RawInputEvent::Keyboard {
                    vk: 0xE8,
                    scan: 0x56,
                    flags: KEYEVENTF_SCANCODE_ | KEYEVENTF_EXTENDEDKEY_ | KEYEVENTF_KEYUP_,
                    extra: MKMACRO_EXTRA_INFO,
                },
            ]
        );
    }
}
