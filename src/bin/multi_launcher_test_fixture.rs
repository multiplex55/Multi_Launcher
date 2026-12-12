//! Disposable native windows for launcher acceptance tests.
#![cfg_attr(windows, windows_subsystem = "windows")]

const USAGE: &str = "multi_launcher_test_fixture [--input-witness] [--editable-witness] --window TITLE X Y WIDTH HEIGHT [--window TITLE X Y WIDTH HEIGHT ...]";

#[cfg(windows)]
fn main() -> anyhow::Result<()> {
    use anyhow::{Context as _, ensure};

    let mut args = std::env::args().skip(1).peekable();
    if args
        .peek()
        .is_some_and(|arg| arg == "--help" || arg == "-h")
    {
        println!("{USAGE}");
        return Ok(());
    }

    let mut windows = Vec::new();
    let mut input_witness = false;
    let mut editable_witness = false;
    while let Some(flag) = args.next() {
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
        });
    }
    ensure!(!windows.is_empty(), "{USAGE}");
    if input_witness || editable_witness {
        for window in &mut windows {
            window.input_witness = true;
            window.editable_witness = editable_witness;
        }
    }
    native::run(windows)
}

#[cfg(not(windows))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("The native fixture requires Windows. {USAGE}")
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
            UI::Input::KeyboardAndMouse::SetFocus,
            UI::WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DispatchMessageW, ES_AUTOHSCROLL, ES_LEFT,
                GetMessageW, IDC_ARROW, LoadCursorW, MSG, PostQuitMessage, RegisterClassW, SW_SHOW,
                ShowWindow, TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CHAR, WM_DESTROY,
                WM_KEYDOWN, WM_KEYUP, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP,
                WM_MOUSEMOVE, WM_MOUSEWHEEL, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_SETFOCUS, WM_SYSCHAR,
                WM_SYSKEYDOWN, WM_SYSKEYUP, WNDCLASSW, WS_BORDER, WS_CHILD, WS_OVERLAPPEDWINDOW,
                WS_TABSTOP, WS_VISIBLE,
            },
        },
        core::{Error, PCWSTR, w},
    };

    thread_local! {
        static OPEN_WINDOWS: Cell<usize> = const { Cell::new(0) };
        static INPUT_WITNESSES: RefCell<HashMap<isize, InputWitness>> = RefCell::default();
        static ROOT_WINDOWS: RefCell<HashSet<isize>> = RefCell::default();
        static EDIT_WITNESSES: RefCell<HashMap<isize, HWND>> = RefCell::default();
    }

    #[derive(Default)]
    struct InputWitness {
        key_messages: u64,
        text_chars: u64,
        mouse_events: u64,
        last_event: String,
    }

    pub(super) struct WindowSpec {
        pub title: String,
        pub x: i32,
        pub y: i32,
        pub width: i32,
        pub height: i32,
        pub input_witness: bool,
        pub editable_witness: bool,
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
        if EDIT_WITNESSES.with(|edits| edits.borrow().contains_key(&(hwnd.0 as isize))) {
            draw_text(
                dc,
                16,
                114,
                "Editable witness: type here to confirm the exact focused Edit target",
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
            && let Some(edit) =
                EDIT_WITNESSES.with(|edits| edits.borrow().get(&(hwnd.0 as isize)).copied())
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
                    let edit = CreateWindowExW(
                        WINDOW_EX_STYLE::default(),
                        w!("EDIT"),
                        w!(""),
                        WS_CHILD
                            | WS_VISIBLE
                            | WS_TABSTOP
                            | WS_BORDER
                            | WINDOW_STYLE((ES_AUTOHSCROLL | ES_LEFT) as u32),
                        16,
                        132,
                        spec.width.saturating_sub(40).max(160),
                        28,
                        hwnd,
                        None,
                        instance,
                        None,
                    )?;
                    EDIT_WITNESSES.with(|edits| {
                        edits.borrow_mut().insert(hwnd.0 as isize, edit);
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
                        let _ = TranslateMessage(&message);
                        DispatchMessageW(&message);
                    }
                }
            }
        }
    }
}
