#[cfg(windows)]
mod shortcut;
#[cfg(windows)]
pub use shortcut::{checked_local_directory, checked_local_file, launch_shortcut, launch_shortcut_if_current, launch_shortcut_if_current_with_paths, ordinary_local_path_is_admissible, shortcut_path_is_admissible};

use std::{ffi::OsStr, path::Path};

pub fn launch(path: &str, args: Option<&str>) -> anyhow::Result<()> {
    launch_with_identity(path, args).map(|_| ())
}

/// Open the exact target through the operating system's registered association.
#[cfg(windows)]
pub fn launch_association(target: impl AsRef<OsStr>) -> anyhow::Result<()> {
    launch_association_if_current(target, || true)
}

#[cfg(windows)]
pub fn launch_association_if_current(target: impl AsRef<OsStr>, is_current: impl FnOnce() -> bool) -> anyhow::Result<()> {
    use anyhow::Context as _;
    use std::os::windows::ffi::OsStrExt;
    use windows::{
        Win32::{
            Foundation::HWND,
            System::Com::{
                COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
            },
            UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
        },
        core::{PCWSTR, w},
    };

    let mut wide: Vec<u16> = target.as_ref().encode_wide().collect();
    anyhow::ensure!(
        !wide.contains(&0),
        "Association target contains a NUL character"
    );
    wide.push(0);
    // Some association handlers use apartment-threaded Shell extensions. The
    // synchronous call keeps the literal UTF-16 target alive and COM balanced.
    let result = unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE)
            .ok()
            .context("Could not initialize COM for the Windows association")?;
        if !is_current() {
            CoUninitialize();
            anyhow::bail!("Indexed application is no longer current");
        }
        let result = ShellExecuteW(
            HWND::default(),
            w!("open"),
            PCWSTR(wide.as_ptr()),
            PCWSTR::null(),
            PCWSTR::null(),
            SW_SHOWNORMAL,
        );
        CoUninitialize();
        result
    };
    let code = result.0 as isize;
    anyhow::ensure!(code > 32, "Shell association failed with code {code}");
    Ok(())
}

#[cfg(not(windows))]
pub fn launch_association(target: impl AsRef<OsStr>) -> anyhow::Result<()> {
    launch_association_if_current(target, || true)
}

#[cfg(not(windows))]
pub fn launch_association_if_current(target: impl AsRef<OsStr>, is_current: impl FnOnce() -> bool) -> anyhow::Result<()> {
    anyhow::ensure!(is_current(), "Indexed application is no longer current");
    open::that(target).map_err(Into::into)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LaunchIdentity {
    pub pid: Option<u32>,
    pub target: String,
    pub birth: Option<u64>,
}

#[cfg(windows)]
fn child_creation_filetime(child: &std::process::Child) -> Option<u64> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::Foundation::{FILETIME, HANDLE};
    use windows::Win32::System::Threading::GetProcessTimes;
    let (mut created, mut exited, mut kernel, mut user) =
        (FILETIME::default(), FILETIME::default(), FILETIME::default(), FILETIME::default());
    // The child owns this handle throughout the query.
    unsafe { GetProcessTimes(HANDLE(child.as_raw_handle()), &mut created, &mut exited, &mut kernel, &mut user) }.ok()?;
    let birth = (u64::from(created.dwHighDateTime) << 32) | u64::from(created.dwLowDateTime);
    (birth != 0).then_some(birth)
}

#[cfg(not(windows))]
fn child_creation_filetime(_: &std::process::Child) -> Option<u64> { None }

/// Launch an external target while retaining process identity when the platform launcher exposes it.
pub fn launch_with_identity(path: &str, args: Option<&str>) -> anyhow::Result<LaunchIdentity> {
    launch_with_identity_if_current(path, args, || true)
}

/// Whether the stock launcher invokes a process directly for this target.
pub fn launch_uses_process(path: &str, args: Option<&str>) -> bool {
    Path::new(path).extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"))
        || args.is_some_and(|args| !args.trim().is_empty())
}

pub fn launch_with_identity_if_current(path: &str, args: Option<&str>, is_current: impl FnOnce() -> bool) -> anyhow::Result<LaunchIdentity> {
    let use_process = launch_uses_process(path, args);
    let path = Path::new(path);
    if use_process {
        let mut command = std::process::Command::new(path);
        if let Some(arg_str) = args {
            let arg_str = arg_str.trim();
            if !arg_str.is_empty() {
                if let Some(list) = shlex::split(arg_str) {
                    command.args(list);
                } else {
                    command.args(arg_str.split_whitespace());
                }
            }
        }
        anyhow::ensure!(is_current(), "Indexed application is no longer current");
        command
            .spawn()
            .map(|child| LaunchIdentity {
                pid: Some(child.id()),
                birth: child_creation_filetime(&child),
                target: path.to_string_lossy().into_owned(),
            })
            .map_err(|e| e.into())
    } else {
        anyhow::ensure!(is_current(), "Indexed application is no longer current");
        open::that(path)
            .map(|_| LaunchIdentity {
                pid: None,
                birth: None,
                target: path.to_string_lossy().into_owned(),
            })
            .map_err(Into::into)
    }
}

#[cfg(test)]
mod launch_branch_tests {
    #[test]
    fn stock_launch_branch_depends_on_exe_or_nonblank_arguments() {
        use super::launch_uses_process;
        assert!(launch_uses_process("tool.EXE", None));
        assert!(launch_uses_process("tool.py", Some("--flag")));
        assert!(!launch_uses_process("tool.py", None));
        assert!(!launch_uses_process("tool.cmd", Some("  ")));
    }
}

#[cfg(all(test, windows))]
mod tests {
    #[test]
    fn association_rejects_embedded_nul_before_shell_handoff() {
        assert!(super::launch_association(std::ffi::OsStr::new("target\0other")).is_err());
    }

    #[test]
    fn guarded_effects_refuse_revoked_authority() {
        let association = super::launch_association_if_current("unused.txt", || false).unwrap_err();
        assert_eq!(association.to_string(), "Indexed application is no longer current");
        let process = super::launch_with_identity_if_current("unused.exe", None, || false).unwrap_err();
        assert_eq!(process.to_string(), "Indexed application is no longer current");
    }
}
