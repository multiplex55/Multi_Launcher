use std::{
    env, io,
    path::{Path, PathBuf},
    process::Command,
};

use crate::process::configure_background_command;

use super::NoteExternalOpen;

const NOTE_PATH_ENV: &str = "ML_NOTE_EXTERNAL_PATH";
const NVIM_SCRIPT: &str = "& nvim -- $env:ML_NOTE_EXTERNAL_PATH";

pub fn spawn_external(path: &Path, choice: NoteExternalOpen) -> io::Result<()> {
    match choice {
        NoteExternalOpen::Powershell => build_nvim_command(path).0.spawn().map(|_| ()),
        NoteExternalOpen::Wezterm => build_wezterm_command(path)
            .0
            .spawn()
            .or_else(|_| build_nvim_command(path).0.spawn())
            .map(|_| ()),
        NoteExternalOpen::Notepad => notepad_command(path).spawn().map(|_| ()),
        NoteExternalOpen::Neither => Ok(()),
    }
}

fn detect_shell() -> Option<PathBuf> {
    let ps7_path = env::var_os("ML_PWSH7_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe"));
    if ps7_path.is_file() {
        return Some(ps7_path);
    }
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|dir| dir.join("powershell.exe"))
        .find(|shell| shell.is_file())
}

pub fn build_nvim_command(note_path: &Path) -> (Command, String) {
    let shell = detect_shell();
    let cmd = nvim_command(note_path, shell.as_deref());
    let cmd_str = format!("{cmd:?}");
    (cmd, cmd_str)
}

fn nvim_command(note_path: &Path, shell: Option<&Path>) -> Command {
    if let Some(shell) = shell {
        let mut cmd = Command::new(shell);
        cmd.args(["-NoLogo", "-NoExit", "-Command", NVIM_SCRIPT]);
        cmd.env(NOTE_PATH_ENV, note_path);
        return cmd;
    }

    let mut cmd = Command::new("nvim.exe");
    cmd.arg("--").arg(note_path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        use windows::Win32::System::Threading::CREATE_NEW_CONSOLE;

        cmd.creation_flags(CREATE_NEW_CONSOLE.0);
    }
    cmd
}

pub fn build_wezterm_command(note_path: &Path) -> (Command, String) {
    let mut cmd = Command::new("wezterm");
    cmd.args(["start", "--", "nvim", "--"]).arg(note_path);
    configure_background_command(&mut cmd);
    let cmd_str = format!("{cmd:?}");
    (cmd, cmd_str)
}

fn notepad_command(note_path: &Path) -> Command {
    let mut cmd = Command::new("notepad.exe");
    cmd.arg(note_path);
    cmd
}

#[cfg(test)]
mod tests {
    use std::{ffi::OsStr, path::Path};

    use super::{NOTE_PATH_ENV, NVIM_SCRIPT, build_wezterm_command, notepad_command, nvim_command};

    const NOTE: &str = r"C:\Notes\日本語 & [x] ('draft') $env %TEMP% !.md";

    #[test]
    fn powershell_passes_the_exact_path_as_environment_data() {
        let path = Path::new(NOTE);
        for shell in ["pwsh.exe", "powershell.exe"] {
            let cmd = nvim_command(path, Some(Path::new(shell)));
            assert_eq!(cmd.get_program(), OsStr::new(shell));
            assert_eq!(
                cmd.get_args().collect::<Vec<_>>(),
                ["-NoLogo", "-NoExit", "-Command", NVIM_SCRIPT].map(OsStr::new)
            );
            assert_eq!(
                cmd.get_envs().collect::<Vec<_>>(),
                [(OsStr::new(NOTE_PATH_ENV), Some(path.as_os_str()))]
            );
            assert!(!NVIM_SCRIPT.contains(NOTE));
        }
    }

    #[test]
    fn terminal_and_notepad_commands_pass_literal_paths_as_one_argument() {
        let path = Path::new(NOTE);
        let direct = nvim_command(path, None);
        assert_eq!(direct.get_program(), "nvim.exe");
        assert_eq!(
            direct.get_args().collect::<Vec<_>>(),
            ["--", NOTE].map(OsStr::new)
        );
        assert!(direct.get_envs().next().is_none());

        let (wezterm, _) = build_wezterm_command(path);
        assert_eq!(wezterm.get_program(), "wezterm");
        assert_eq!(
            wezterm.get_args().collect::<Vec<_>>(),
            ["start", "--", "nvim", "--", NOTE].map(OsStr::new)
        );

        let notepad = notepad_command(path);
        assert_eq!(notepad.get_program(), "notepad.exe");
        assert_eq!(notepad.get_args().collect::<Vec<_>>(), [path.as_os_str()]);
    }
}
