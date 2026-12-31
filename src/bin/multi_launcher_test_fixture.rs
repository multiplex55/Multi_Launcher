//! Disposable native windows for launcher acceptance tests.
#![cfg_attr(windows, windows_subsystem = "windows")]

const USAGE: &str = "multi_launcher_test_fixture [--cwd-witness] [--input-witness] [--editable-witness | --editable-key-witness | --editable-pointer-witness] --window TITLE X Y WIDTH HEIGHT [--window TITLE X Y WIDTH HEIGHT ...]\nmulti_launcher_test_fixture --launcher-level PID";

#[cfg(any(windows, test))]
fn pointer_witness_text() -> String {
    (1..=80)
        .map(|line| format!("Synthetic pointer witness line {line:02}\r\n"))
        .collect()
}

#[cfg(any(windows, test))]
fn level_pid<'a>(mut args: impl Iterator<Item = &'a str>) -> anyhow::Result<u32> {
    let pid = args.next().unwrap_or_default();
    anyhow::ensure!(
        !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) && args.next().is_none(),
        "{USAGE}"
    );
    let pid = pid.parse::<u32>()?;
    anyhow::ensure!(pid != 0, "{USAGE}");
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::{level_pid, pointer_witness_text};

    #[test]
    fn pointer_witness_has_scrollable_synthetic_lines() {
        let text = pointer_witness_text();
        assert!(text.starts_with("Synthetic pointer witness line 01\r\n"));
        assert!(text.ends_with("Synthetic pointer witness line 80\r\n"));
        assert_eq!(text.split_inclusive("\r\n").count(), 80);
    }

    #[test]
    fn launcher_level_requires_one_positive_decimal_pid() {
        assert_eq!(level_pid(["12345"].into_iter()).unwrap(), 12345);
        assert!(level_pid(std::iter::empty()).is_err());
        for invalid in ["", "0", "+23", "-1", "0x12", " 8", "4294967296"] {
            assert!(level_pid([invalid].into_iter()).is_err());
        }
        assert!(level_pid(["23", "--window"].into_iter()).is_err());
        assert!(level_pid(["23", "24"].into_iter()).is_err());
    }
}

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use anyhow::{Context as _, ensure};

    let mut args = std::env::args().skip(1).peekable();
    if args.next_if(|arg| arg == "--launcher-level").is_some() {
        let rest: Vec<_> = args.collect();
        return level::report(level_pid(rest.iter().map(String::as_str))?);
    }
    if args
        .peek()
        .is_some_and(|arg| arg == "--help" || arg == "-h")
    {
        println!("{USAGE}");
        return Ok(());
    }

    let mut windows = Vec::new();
    let mut cwd_witness = false;
    let mut input_witness = false;
    let mut editable_witness = false;
    let mut editable_key_witness = false;
    let mut editable_pointer_witness = false;
    while let Some(flag) = args.next() {
        if flag == "--cwd-witness" {
            ensure!(!cwd_witness, "Specify --cwd-witness only once");
            cwd_witness = true;
            continue;
        }
        if flag == "--input-witness" {
            ensure!(!input_witness, "Specify --input-witness only once");
            input_witness = true;
            continue;
        }
        if flag == "--editable-witness" {
            ensure!(!editable_witness, "Specify --editable-witness only once");
            editable_witness = true;
            continue;
        }
        if flag == "--editable-key-witness" {
            ensure!(
                !editable_key_witness,
                "Specify --editable-key-witness only once"
            );
            editable_key_witness = true;
            continue;
        }
        if flag == "--editable-pointer-witness" {
            ensure!(
                !editable_pointer_witness,
                "Specify --editable-pointer-witness only once"
            );
            editable_pointer_witness = true;
            continue;
        }
        ensure!(flag == "--window", "{USAGE}");
        let title = args.next().context(USAGE)?;
        ensure!(!title.trim().is_empty(), "Window title must not be empty");
        let mut number = || -> anyhow::Result<i32> {
            args.next()
                .context(USAGE)?
                .parse()
                .context("Invalid window coordinate")
        };
        let (x, y, width, height) = (number()?, number()?, number()?, number()?);
        ensure!(
            width > 0 && height > 0,
            "Window dimensions must be positive"
        );
        windows.push(native::WindowSpec {
            title,
            x,
            y,
            width,
            height,
            input_witness: false,
            editable_witness: false,
            editable_key_witness: false,
            editable_pointer_witness: false,
        });
    }
    ensure!(!windows.is_empty(), "{USAGE}");
    if cwd_witness {
        let cwd = std::env::current_dir().context("Read fixture working directory")?;
        let path = cwd.to_str().context("Fixture path is not Unicode")?;
        for window in &mut windows {
            window.title.push_str(" | ");
            window.title.push_str(path);
        }
    }
    if input_witness || editable_witness || editable_key_witness || editable_pointer_witness {
        for window in &mut windows {
            window.input_witness = true;
            window.editable_witness = editable_witness || editable_key_witness || editable_pointer_witness;
            window.editable_key_witness = editable_key_witness;
            window.editable_pointer_witness = editable_pointer_witness;
        }
    }
    native::run(windows)
}

#[cfg(not(windows))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("The native fixture requires Windows. {USAGE}")
}

#[cfg(windows)]
mod level {
    use anyhow::{Context, Result, ensure};
    use std::{ffi::OsString, os::windows::ffi::OsStringExt, path::PathBuf};
    use windows::{
        Win32::{
            Foundation::{
                BOOL, CloseHandle, ERROR_SUCCESS, GetLastError, HANDLE, HWND, LPARAM, RECT,
                SetLastError, WAIT_TIMEOUT,
            },
            System::Threading::{
                OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
                PROCESS_SYNCHRONIZE, QueryFullProcessImageNameW, WaitForSingleObject,
            },
            UI::WindowsAndMessaging::{
                EnumWindows, GWL_EXSTYLE, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
                GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_TOPMOST,
            },
        },
        core::PWSTR,
    };

    struct Process(HANDLE);

    impl Drop for Process {
        fn drop(&mut self) {
            // This is the only owner of the handle returned by OpenProcess.
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    impl Process {
        fn check_alive(&self) -> Result<()> {
            ensure!(
                unsafe { WaitForSingleObject(self.0, 0) } == WAIT_TIMEOUT,
                "Launcher process no longer live"
            );
            Ok(())
        }

        fn launcher(pid: u32) -> Result<Self> {
            let process = Self(unsafe {
                OpenProcess(
                    PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SYNCHRONIZE,
                    false,
                    pid,
                )?
            });
            let mut path = vec![0u16; 32768];
            let mut len = path.len() as u32;
            // The path buffer stays allocated for the synchronous query.
            unsafe {
                QueryFullProcessImageNameW(
                    process.0,
                    PROCESS_NAME_FORMAT(0),
                    PWSTR(path.as_mut_ptr()),
                    &mut len,
                )?;
            }
            let actual = PathBuf::from(OsString::from_wide(&path[..len as usize]));
            let expected = std::env::current_exe()?.with_file_name("multi_launcher.exe");
            ensure!(
                actual.canonicalize()? == expected.canonicalize()?,
                "Wrong launcher image"
            );
            process.check_alive()?;
            Ok(process)
        }
    }

    #[derive(Clone, Copy, Eq, PartialEq)]
    enum Role {
        Launcher,
        Settings,
        Snippets,
    }

    fn identify(hwnd: HWND, pid: u32) -> Option<(Role, bool)> {
        let mut owner = 0;
        // Filter by PID before querying any window text. The buffer is longer
        // than every allowed caption, so a truncated caption cannot match.
        if unsafe { GetWindowThreadProcessId(hwnd, Some(&mut owner)) } == 0 || owner != pid {
            return None;
        }
        let mut title = [0u16; 64];
        let len = unsafe { GetWindowTextW(hwnd, &mut title) };
        let matched = match String::from_utf16(&title[..len as usize]).ok()?.as_str() {
            "Multi Lnchr" => Some((Role::Launcher, false)),
            "Multi Launcher GPUI Foundation" => Some((Role::Launcher, true)),
            "Settings — 1" => Some((Role::Settings, false)),
            "Multi Launcher Settings" => Some((Role::Settings, true)),
            "Snippets" => Some((Role::Snippets, true)),
            _ => None,
        }?;
        (matched.0 == Role::Launcher || unsafe { IsWindowVisible(hwnd) }.as_bool())
            .then_some(matched)
    }

    #[derive(Default, PartialEq)]
    struct Scan {
        pid: u32,
        matches: Vec<(HWND, Role, bool)>,
    }

    fn scan(pid: u32) -> Result<Scan> {
        unsafe extern "system" fn visit(hwnd: HWND, param: LPARAM) -> BOOL {
            // EnumWindows invokes callbacks synchronously with our live Scan.
            let scan = unsafe { &mut *(param.0 as *mut Scan) };
            if let Some((role, gpui)) = identify(hwnd, scan.pid) {
                scan.matches.push((hwnd, role, gpui));
            }
            BOOL(1)
        }
        let mut scan = Scan {
            pid,
            ..Default::default()
        };
        unsafe { EnumWindows(Some(visit), LPARAM(&mut scan as *mut Scan as isize))? };
        Ok(scan)
    }

    pub(super) fn report(pid: u32) -> Result<()> {
        let process = Process::launcher(pid)?;
        let first = scan(pid)?;
        let (_, _, gpui) = first
            .matches
            .iter()
            .find(|(_, role, _)| *role == Role::Launcher)
            .context("Missing launcher")?;
        ensure!(
            first.matches.iter().all(|(_, _, backend)| backend == gpui)
                && first
                    .matches
                    .iter()
                    .enumerate()
                    .all(|(index, (_, role, _))| first.matches[..index]
                        .iter()
                        .all(|(_, other, _)| role != other)),
            "Ambiguous launcher or utility windows"
        );
        let foreground = unsafe { GetForegroundWindow() };
        let mut rows = Vec::new();
        for &(hwnd, role, _) in &first.matches {
            let mut rect = RECT::default();
            // Read only the enumerated windows. Zero is also a valid style.
            unsafe { GetWindowRect(hwnd, &mut rect)? };
            unsafe { SetLastError(ERROR_SUCCESS) };
            let style = unsafe { GetWindowLongPtrW(hwnd, GWL_EXSTYLE) };
            ensure!(
                style != 0 || unsafe { GetLastError() } == ERROR_SUCCESS,
                "Unreadable window level"
            );
            let visible = unsafe { IsWindowVisible(hwnd) }.as_bool();
            let minimized = unsafe { IsIconic(hwnd) }.as_bool();
            rows.push((
                hwnd,
                role,
                rect,
                style as u32 & WS_EX_TOPMOST.0 != 0,
                visible,
                minimized,
            ));
        }
        // Revalidate the ordered identities before emitting any part of the snapshot.
        ensure!(
            scan(pid)? == first && unsafe { GetForegroundWindow() } == foreground,
            "Window state changed"
        );
        process.check_alive()?;
        let (_, _, root, ..) = rows
            .iter()
            .find(|(_, role, ..)| *role == Role::Launcher)
            .context("Missing launcher bounds")?;
        for (z, &(hwnd, role, rect, topmost, visible, minimized)) in rows.iter().enumerate() {
            let label = match role {
                Role::Launcher => "launcher",
                Role::Settings => "settings",
                Role::Snippets => "snippets",
            };
            let overlap = if role != Role::Launcher {
                let intersects = rect.left < root.right
                    && rect.right > root.left
                    && rect.top < root.bottom
                    && rect.bottom > root.top;
                format!(" overlap={intersects}")
            } else {
                String::new()
            };
            println!(
                "{label} hwnd={} rect={},{},{},{} topmost={topmost} foreground={} visible={visible} minimized={minimized} z={z}{overlap}",
                hwnd.0 as usize,
                rect.left,
                rect.top,
                rect.right,
                rect.bottom,
                hwnd == foreground
            );
        }
        Ok(())
    }
}

#[cfg(windows)]
mod native {
    use std::{
        cell::{Cell, RefCell},
        collections::{HashMap, HashSet},
        os::windows::ffi::OsStrExt,
    };
    use windows::{
        Win32::{
            Foundation::{BOOL, COLORREF, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
            Graphics::Gdi::{
                BeginPaint, COLOR_WINDOW, HBRUSH, InvalidateRect, PAINTSTRUCT, SetBkMode,
                SetTextColor, TRANSPARENT, TextOutW,
            },
            System::LibraryLoader::GetModuleHandleW,
            UI::{
                Controls::{EM_GETFIRSTVISIBLELINE, EM_GETSEL, EM_SETSEL},
                Input::KeyboardAndMouse::SetFocus,
            },
            UI::WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DispatchMessageW, ES_AUTOHSCROLL, ES_AUTOVSCROLL,
                ES_LEFT, ES_MULTILINE, GetMessageW, IDC_ARROW, LoadCursorW, MSG, PostQuitMessage,
                RegisterClassW, SB_TOP, SW_SHOW, SendMessageW, ShowWindow, TranslateMessage,
                WINDOW_EX_STYLE, WINDOW_STYLE, WM_CHAR, WM_DESTROY,
                WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
                WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETFOCUS, WM_SYSCHAR,
                WM_SYSKEYDOWN, WM_SYSKEYUP, WM_VSCROLL, WNDCLASSW, WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW,
                WS_TABSTOP, WS_VISIBLE, WS_VSCROLL,
            },
        },
        core::{Error, PCWSTR, w},
    };

    thread_local! {
        static OPEN_WINDOWS: Cell<usize> = const { Cell::new(0) };
        static INPUT_WITNESSES: RefCell<HashMap<isize, InputWitness>> = RefCell::default();
        static ROOT_WINDOWS: RefCell<HashSet<isize>> = RefCell::default();
        static EDIT_WITNESSES: RefCell<HashMap<isize, EditWitness>> = RefCell::default();
    }

    #[derive(Default)]
    struct InputWitness {
        key_messages: u64,
        text_chars: u64,
        mouse_events: u64,
        last_event: String,
    }

    struct EditWitness {
        hwnd: HWND,
        observe_keys: bool,
        keys: KeyWitness,
        pointer: Option<PointerWitness>,
    }

    #[derive(Default)]
    struct PointerWitness {
        left_downs: u64,
        left_ups: u64,
        wheels: u64,
    }

    #[derive(Default)]
    struct KeyWitness {
        initial_key_downs: u64,
        repeat_key_downs: u64,
        key_ups: u64,
        held_keys: HashSet<u32>,
        last_key: Option<u32>,
    }

    pub(super) struct WindowSpec {
        pub title: String,
        pub x: i32,
        pub y: i32,
        pub width: i32,
        pub height: i32,
        pub input_witness: bool,
        pub editable_witness: bool,
        pub editable_key_witness: bool,
        pub editable_pointer_witness: bool,
    }

    fn draw_text(dc: windows::Win32::Graphics::Gdi::HDC, x: i32, y: i32, text: &str) {
        let wide = text.encode_utf16().collect::<Vec<_>>();
        let _ = unsafe { TextOutW(dc, x, y, &wide) };
    }

    fn paint_input_witness(hwnd: HWND) {
        let (key_messages, text_chars, mouse_events, last_event) = INPUT_WITNESSES
            .with(|witnesses| {
                witnesses.borrow().get(&(hwnd.0 as isize)).map(|witness| {
                    (
                        witness.key_messages,
                        witness.text_chars,
                        witness.mouse_events,
                        witness.last_event.clone(),
                    )
                })
            })
            .unwrap_or_default();

        let mut paint = PAINTSTRUCT::default();
        let dc = unsafe { BeginPaint(hwnd, &mut paint) };
        if dc.0.is_null() {
            let _ = unsafe { windows::Win32::Graphics::Gdi::EndPaint(hwnd, &paint) };
            return;
        }
        unsafe {
            let _ = SetBkMode(dc, TRANSPARENT);
            let _ = SetTextColor(dc, COLORREF(0x00000000));
        }
        draw_text(dc, 16, 18, "Disposable input witness for this window");
        draw_text(
            dc,
            16,
            42,
            &format!("Keyboard: {key_messages} key messages, {text_chars} text character messages"),
        );
        draw_text(dc, 16, 66, &format!("Mouse: {mouse_events} input messages"));
        let last_event = if last_event.is_empty() {
            "none"
        } else {
            &last_event
        };
        draw_text(dc, 16, 90, &format!("Last input: {last_event}"));
        let edit_witness = EDIT_WITNESSES.with(|edits| {
            edits.borrow().get(&(hwnd.0 as isize)).map(|edit| {
                (
                    edit.observe_keys,
                    edit.keys.initial_key_downs,
                    edit.keys.repeat_key_downs,
                    edit.keys.key_ups,
                    edit.keys.last_key,
                    edit.keys
                        .last_key
                        .is_some_and(|key| edit.keys.held_keys.contains(&key)),
                )
            })
        });
        if edit_witness.is_some() {
            draw_text(
                dc,
                16,
                114,
                "Editable witness: type here to confirm the exact focused Edit target",
            );
        }
        if let Some((true, initial_downs, repeat_downs, key_ups, last_key, is_held)) = edit_witness
        {
            draw_text(
                dc,
                16,
                174,
                &format!(
                    "Edit keys: {initial_downs} initial down, {repeat_downs} repeat, {key_ups} up"
                ),
            );
            let last_key =
                last_key.map_or_else(|| "none".to_owned(), |key| format!("VK 0x{key:02X}"));
            draw_text(
                dc,
                16,
                198,
                &format!("Last Edit key: {last_key}; logically held: {is_held}"),
            );
        }
        let pointer = EDIT_WITNESSES.with(|edits| {
            edits.borrow().get(&(hwnd.0 as isize)).and_then(|edit| {
                edit.pointer.as_ref().map(|pointer| {
                    (edit.hwnd, pointer.left_downs, pointer.left_ups, pointer.wheels)
                })
            })
        });
        if let Some((edit, downs, ups, wheels)) = pointer {
            let (mut start, mut end) = (0u32, 0u32);
            let first_visible = unsafe {
                SendMessageW(
                    edit,
                    EM_GETSEL,
                    WPARAM(&mut start as *mut _ as usize),
                    LPARAM(&mut end as *mut _ as isize),
                );
                SendMessageW(edit, EM_GETFIRSTVISIBLELINE, WPARAM(0), LPARAM(0)).0
            };
            draw_text(
                dc,
                16,
                258,
                &format!("Edit pointer: {downs} left down, {ups} left up, {wheels} wheel"),
            );
            draw_text(
                dc,
                16,
                282,
                &format!("Edit selection: {start}..{end}, first visible line: {first_visible}"),
            );
        }
        let _ = unsafe { windows::Win32::Graphics::Gdi::EndPaint(hwnd, &paint) };
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_SETFOCUS
            && let Some(edit) = EDIT_WITNESSES
                .with(|edits| edits.borrow().get(&(hwnd.0 as isize)).map(|edit| edit.hwnd))
        {
            unsafe {
                let _ = SetFocus(edit);
            }
        }

        let observed = INPUT_WITNESSES.with(|witnesses| {
            let Ok(mut witnesses) = witnesses.try_borrow_mut() else {
                return false;
            };
            let Some(witness) = witnesses.get_mut(&(hwnd.0 as isize)) else {
                return false;
            };
            let Some(event) = (match message {
                WM_KEYDOWN | WM_SYSKEYDOWN => Some(format!("key-down 0x{:02X}", wparam.0)),
                WM_KEYUP | WM_SYSKEYUP => Some(format!("key-up 0x{:02X}", wparam.0)),
                WM_CHAR | WM_SYSCHAR => Some("text character".to_owned()),
                WM_MOUSEMOVE => Some("mouse move".to_owned()),
                WM_MOUSEWHEEL => Some("mouse wheel".to_owned()),
                WM_LBUTTONDOWN | WM_LBUTTONUP => Some("left button".to_owned()),
                WM_MBUTTONDOWN | WM_MBUTTONUP => Some("middle button".to_owned()),
                WM_RBUTTONDOWN | WM_RBUTTONUP => Some("right button".to_owned()),
                _ => None,
            }) else {
                return false;
            };
            match message {
                WM_KEYDOWN | WM_SYSKEYDOWN | WM_KEYUP | WM_SYSKEYUP => {
                    witness.key_messages = witness.key_messages.saturating_add(1);
                }
                WM_CHAR | WM_SYSCHAR => {
                    witness.text_chars = witness.text_chars.saturating_add(1);
                }
                _ => witness.mouse_events = witness.mouse_events.saturating_add(1),
            }
            witness.last_event = event;
            true
        });
        if observed {
            unsafe {
                let _ = InvalidateRect(hwnd, None, BOOL(1));
            }
        }

        if message == windows::Win32::UI::WindowsAndMessaging::WM_PAINT {
            let is_witness = INPUT_WITNESSES
                .with(|witnesses| witnesses.borrow().contains_key(&(hwnd.0 as isize)));
            if is_witness {
                paint_input_witness(hwnd);
                return LRESULT(0);
            }
        }

        if message == WM_DESTROY {
            let is_root = ROOT_WINDOWS.with(|roots| roots.borrow_mut().remove(&(hwnd.0 as isize)));
            if !is_root {
                return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
            }
            INPUT_WITNESSES.with(|witnesses| {
                witnesses.borrow_mut().remove(&(hwnd.0 as isize));
            });
            EDIT_WITNESSES.with(|edits| {
                edits.borrow_mut().remove(&(hwnd.0 as isize));
            });
            if OPEN_WINDOWS.with(|count| {
                let remaining = count.get().saturating_sub(1);
                count.set(remaining);
                remaining == 0
            }) {
                // The fixture owns this thread's message loop.
                unsafe { PostQuitMessage(0) };
            }
            return LRESULT(0);
        }
        // Forward all other messages for these standard overlapped windows.
        unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
    }

    fn observe_edit_key(message: &MSG) -> Option<HWND> {
        if message.message != WM_KEYDOWN && message.message != WM_KEYUP {
            return None;
        }

        EDIT_WITNESSES.with(|edits| {
            let mut edits = edits.borrow_mut();
            let (root, edit) = edits
                .iter_mut()
                .find(|(_, edit)| edit.hwnd == message.hwnd && edit.observe_keys)?;
            let key = message.wParam.0 as u32;
            edit.keys.last_key = Some(key);
            if message.message == WM_KEYDOWN {
                let lparam = message.lParam.0 as u32;
                // Bit 30 distinguishes an initial down from an autorepeat.
                if lparam & (1 << 30) == 0 {
                    edit.keys.initial_key_downs = edit.keys.initial_key_downs.saturating_add(1);
                } else {
                    // The low word reports how many repeats this message represents.
                    let repeats = u64::from(lparam as u16).max(1);
                    edit.keys.repeat_key_downs = edit.keys.repeat_key_downs.saturating_add(repeats);
                }
                // Virtual-key codes are byte-sized, so this held-key set is bounded to 256.
                edit.keys.held_keys.insert(key);
            } else {
                edit.keys.key_ups = edit.keys.key_ups.saturating_add(1);
                edit.keys.held_keys.remove(&key);
            }
            Some(HWND(*root as *mut _))
        })
    }

    fn observe_edit_pointer(message: &MSG) -> Option<HWND> {
        if !matches!(message.message, WM_LBUTTONDOWN | WM_LBUTTONUP | WM_MOUSEWHEEL) {
            return None;
        }
        EDIT_WITNESSES.with(|edits| {
            let mut edits = edits.borrow_mut();
            let (root, edit) = edits.iter_mut().find(|(_, edit)| edit.hwnd == message.hwnd)?;
            let pointer = edit.pointer.as_mut()?;
            match message.message {
                WM_LBUTTONDOWN => pointer.left_downs = pointer.left_downs.saturating_add(1),
                WM_LBUTTONUP => pointer.left_ups = pointer.left_ups.saturating_add(1),
                WM_MOUSEWHEEL => pointer.wheels = pointer.wheels.saturating_add(1),
                _ => return None,
            }
            Some(HWND(*root as *mut _))
        })
    }

    pub(super) fn run(windows: Vec<WindowSpec>) -> anyhow::Result<()> {
        let class_name = w!("MultiLauncherTestFixture");
        // All class and window calls stay on this thread. Win32 copies each
        // title during creation, and the class name has static storage.
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let class = WNDCLASSW {
                hInstance: instance,
                lpszClassName: class_name,
                lpfnWndProc: Some(window_proc),
                hCursor: LoadCursorW(None, IDC_ARROW)?,
                hbrBackground: HBRUSH((COLOR_WINDOW.0 as usize + 1) as _),
                ..Default::default()
            };
            if RegisterClassW(&class) == 0 {
                return Err(Error::from_win32().into());
            }
            for spec in windows {
                let title: Vec<_> = std::ffi::OsStr::new(&spec.title)
                    .encode_wide()
                    .chain(std::iter::once(0))
                    .collect();
                let hwnd = CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    class_name,
                    PCWSTR(title.as_ptr()),
                    WS_OVERLAPPEDWINDOW,
                    spec.x,
                    spec.y,
                    spec.width,
                    spec.height,
                    None,
                    None,
                    instance,
                    None,
                )?;
                ROOT_WINDOWS.with(|roots| {
                    roots.borrow_mut().insert(hwnd.0 as isize);
                });
                if spec.input_witness {
                    INPUT_WITNESSES.with(|witnesses| {
                        witnesses
                            .borrow_mut()
                            .insert(hwnd.0 as isize, InputWitness::default());
                    });
                }
                if spec.editable_witness {
                    let pointer_text: Vec<u16> = if spec.editable_pointer_witness {
                        super::pointer_witness_text()
                            .encode_utf16()
                            .chain(std::iter::once(0))
                            .collect()
                    } else {
                        vec![0]
                    };
                    let edit_style = if spec.editable_pointer_witness {
                        WINDOW_STYLE((ES_MULTILINE | ES_AUTOVSCROLL | ES_LEFT) as u32) | WS_VSCROLL
                    } else {
                        WINDOW_STYLE((ES_AUTOHSCROLL | ES_LEFT) as u32)
                    };
                    let edit = CreateWindowExW(
                        WINDOW_EX_STYLE::default(),
                        w!("EDIT"),
                        PCWSTR(pointer_text.as_ptr()),
                        WS_CHILD | WS_VISIBLE | WS_TABSTOP | WS_BORDER | edit_style,
                        16,
                        132,
                        spec.width.saturating_sub(40).max(160),
                        if spec.editable_pointer_witness {
                            116
                        } else {
                            28
                        },
                        hwnd,
                        None,
                        instance,
                        None,
                    )?;
                    if spec.editable_pointer_witness {
                        SendMessageW(edit, EM_SETSEL, WPARAM(0), LPARAM(0));
                        SendMessageW(edit, WM_VSCROLL, WPARAM(SB_TOP.0 as usize), LPARAM(0));
                    }
                    EDIT_WITNESSES.with(|edits| {
                        edits.borrow_mut().insert(
                            hwnd.0 as isize,
                            EditWitness {
                                hwnd: edit,
                                observe_keys: spec.editable_key_witness,
                                keys: KeyWitness::default(),
                                pointer: spec.editable_pointer_witness.then(PointerWitness::default),
                            },
                        );
                    });
                }
                OPEN_WINDOWS.with(|count| count.set(count.get() + 1));
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let mut message = MSG::default();
            loop {
                match GetMessageW(&mut message, None, 0, 0).0 {
                    -1 => return Err(Error::from_win32().into()),
                    0 => return Ok(()),
                    _ => {
                        let pointer_root = observe_edit_pointer(&message);
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                        if let Some(root) = observe_edit_key(&message) {
                            let _ = InvalidateRect(root, None, BOOL(1));
                        }
                        if let Some(root) = pointer_root {
                            let _ = InvalidateRect(root, None, BOOL(1));
                        }
                    }
                }
            }
        }
    }
}
