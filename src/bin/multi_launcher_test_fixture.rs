//! Disposable native windows for launcher acceptance tests.
#![cfg_attr(windows, windows_subsystem = "windows")]

const USAGE: &str = "multi_launcher_test_fixture --window TITLE X Y WIDTH HEIGHT [--window TITLE X Y WIDTH HEIGHT ...]";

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
    while let Some(flag) = args.next() {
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
        });
    }
    ensure!(!windows.is_empty(), "{USAGE}");
    native::run(windows)
}

#[cfg(not(windows))]
fn main() -> anyhow::Result<()> {
    anyhow::bail!("The native fixture requires Windows. {USAGE}")
}

#[cfg(windows)]
mod native {
    use std::{cell::Cell, os::windows::ffi::OsStrExt};
    use windows::{
        Win32::{
            Foundation::{HINSTANCE, HWND, LPARAM, LRESULT, WPARAM},
            Graphics::Gdi::{COLOR_WINDOW, HBRUSH},
            System::LibraryLoader::GetModuleHandleW,
            UI::WindowsAndMessaging::{
                CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, IDC_ARROW,
                LoadCursorW, MSG, PostQuitMessage, RegisterClassW, SW_SHOW, ShowWindow,
                TranslateMessage, WINDOW_EX_STYLE, WM_DESTROY, WNDCLASSW, WS_OVERLAPPEDWINDOW,
            },
        },
        core::{Error, PCWSTR, w},
    };

    thread_local! {
        static OPEN_WINDOWS: Cell<usize> = const { Cell::new(0) };
    }

    pub(super) struct WindowSpec {
        pub title: String,
        pub x: i32,
        pub y: i32,
        pub width: i32,
        pub height: i32,
    }

    unsafe extern "system" fn window_proc(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_DESTROY {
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
