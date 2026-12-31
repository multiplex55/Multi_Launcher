//! Whole-macro effects explicitly started from the GPUI editor.
//! Other admission paths retain their existing capability profiles.
use crate::mkmacro::{
    DiagnosticKind, ExecResult, ExecutionDiagnostic, MkAction, MkCompiledProgram, MkErrorPolicy,
    MkInvocation, MkMacro, MkMacroDocument, MkStep, MkWindowMatcher,
};
use std::{
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
};

#[cfg(test)]
mod tests;
mod clipboard;
pub(super) use clipboard::{check_clipboard, compile_clipboard};

fn invalid(message: &str) -> ExecutionDiagnostic {
    ExecutionDiagnostic::new(DiagnosticKind::InvalidPlan, message)
}

fn executable_name_is_allowed(path: &Path) -> bool {
    let is_exe = path
        .extension()
        .and_then(|part| part.to_str())
        .is_some_and(|part| part.eq_ignore_ascii_case("exe"));
    let Some(name) = path.file_name().and_then(|part| part.to_str()) else {
        return false;
    };
    // Shells and common script hosts require a separate execution policy.
    let shell_or_script_host = [
        "cmd.exe",
        "powershell.exe",
        "pwsh.exe",
        "wscript.exe",
        "cscript.exe",
        "mshta.exe",
        "bash.exe",
        "sh.exe",
        "zsh.exe",
        "fish.exe",
        "python.exe",
        "pythonw.exe",
        "py.exe",
        "node.exe",
        "deno.exe",
        "bun.exe",
        "perl.exe",
        "ruby.exe",
        "php.exe",
        "java.exe",
        "javaw.exe",
        "rundll32.exe",
        "regsvr32.exe",
        "msiexec.exe",
        "wsl.exe",
        "wt.exe",
        "conhost.exe",
        "explorer.exe",
    ];
    is_exe
        && !shell_or_script_host
            .iter()
            .any(|blocked| name.eq_ignore_ascii_case(blocked))
}

fn process_path_syntax(program: &str) -> bool {
    let path = Path::new(program);
    !program.is_empty()
        && program.trim() == program
        && !program.contains("${")
        && !program.chars().any(char::is_control)
        && path.is_absolute()
        && executable_name_is_allowed(path)
        && {
            #[cfg(windows)]
            { windows_path_is_unambiguous(program) }
            #[cfg(not(windows))]
            { true }
        }
}

/// Accept only ordinary drive-rooted paths. Windows path normalization can
/// otherwise introduce device names, alternate streams, or short-name aliases.
fn windows_path_is_unambiguous(program: &str) -> bool {
    let bytes = program.as_bytes();
    if bytes.len() < 4 || !bytes[0].is_ascii_alphabetic()
        || bytes[1] != b':' || bytes[2] != b'\\'
    {
        return false;
    }
    program[3..].split('\\').all(|part| {
        if part.is_empty() || part.trim() != part || part.ends_with('.')
            || part.chars().any(|c| c.is_control() || "<>:\"/|?*~".contains(c))
        {
            return false;
        }
        let stem = part.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
        let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$");
        let port = stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"));
        !reserved && !port.is_some_and(|suffix| matches!(suffix,
            "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
    })
}

fn window_matcher_syntax(matcher: &MkWindowMatcher) -> ExecResult {
    let invalid_matcher = || invalid(
        "Window changes require a literal executable name or path and one specific title or anchored title expression.",
    );
    let Some(process) = matcher.process.as_deref() else { return Err(invalid_matcher()) };
    let name = process.rsplit(['/', '\\']).next().unwrap_or_default();
    let process_is_path = process.contains(['/', '\\']);
    if process.is_empty() || process.trim() != process || process.contains("${")
        || process.chars().any(|c| c.is_control() || "*?\"<>|".contains(c))
        || !name.to_ascii_lowercase().ends_with(".exe") || name.len() <= 4
        || (process_is_path && !windows_path_is_unambiguous(process))
        || (!process_is_path && (process.contains(':') || process.contains('~')))
    {
        return Err(invalid_matcher());
    }
    let literal = |text: &str| {
        !text.trim().is_empty() && text.trim() == text && !text.contains("${")
            && !text.chars().any(char::is_control)
    };
    if matcher.class.as_deref().is_some_and(|class| !literal(class)) {
        return Err(invalid_matcher());
    }
    match (matcher.title.as_deref(), matcher.title_regex.as_deref()) {
        (Some(title), None) if literal(title) => Ok(()),
        (None, Some(pattern)) if literal(pattern) => {
            // Require an anchored, mandatory literal prefix. This rules out
            // catch-all expressions and alternatives that bypass the anchor.
            let pattern = pattern.strip_prefix("(?i)").unwrap_or(pattern);
            let Some(rest) = pattern.strip_prefix('^') else { return Err(invalid_matcher()) };
            let mut chars = rest.chars();
            let first = chars.next();
            if first.is_some_and(char::is_alphanumeric)
                && !matches!(chars.next(), Some('?' | '*' | '{'))
                && !rest.contains('|')
            {
                Ok(())
            } else {
                Err(invalid_matcher())
            }
        }
        _ => Err(invalid_matcher()),
    }
}

/// Validate a mutation target at the worker or backend boundary. Regex parsing
/// is kept out of the editor's inexpensive capability check.
pub(super) fn validate_window_matcher(matcher: &MkWindowMatcher) -> ExecResult {
    window_matcher_syntax(matcher)?;
    if let Some(pattern) = &matcher.title_regex {
        regex::Regex::new(pattern).map_err(|error| {
            ExecutionDiagnostic::new(DiagnosticKind::InvalidRegex,
                format!("Invalid window title expression: {error}"))
        })?;
    }
    Ok(())
}

/// The handles keep the validated file and its path components in place until
/// execution finishes. They are never used to launch an alternate command.
struct LockedExecutable {
    _file: File,
    _ancestors: Vec<File>,
}

#[derive(Default)]
pub(super) struct ProcessPins {
    _executables: Vec<LockedExecutable>,
}

#[cfg(windows)]
fn open_process_file(program: &str) -> Option<(File, Vec<File>)> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use std::fs::OpenOptions;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS,
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW,
            GetFileInformationByHandle, QueryDosDeviceW,
        },
    };
    use windows::core::PCWSTR;

    if !windows_path_is_unambiguous(program) {
        return None;
    }
    let drive = u16::from(program.as_bytes()[0]);
    let root = [drive, b':' as u16, b'\\' as u16, 0];
    let device = [drive, b':' as u16, 0];
    let mut target = [0u16; 4096];
    // SAFETY: both names are NUL-terminated and the target buffer is writable.
    let (drive_type, count) = unsafe {
        (GetDriveTypeW(PCWSTR(root.as_ptr())), QueryDosDeviceW(PCWSTR(device.as_ptr()), Some(&mut target)))
    };
    // Exclude network drives, SUBST mappings, and other DOS device aliases.
    let first_target = target.iter().take_while(|unit| **unit != 0).copied().collect::<Vec<_>>();
    let first_target = String::from_utf16(&first_target).ok()?;
    let volume = first_target.strip_prefix("\\Device\\HarddiskVolume")?;
    if drive_type != 3 || count == 0 || volume.is_empty() || !volume.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }

    let mut directory = std::path::PathBuf::from(&program[..3]);
    let mut ancestors = Vec::new();
    let mut parts = program[3..].split('\\').peekable();
    loop {
        // Opening each component without following a reparse point prevents a
        // junction or symlink from redirecting a later lookup. Deny deletion
        // while the handle is held, including renaming the directory.
        let handle = OpenOptions::new().read(true)
            .share_mode((FILE_SHARE_READ | FILE_SHARE_WRITE).0)
            .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
            .open(&directory).ok()?;
        let metadata = handle.metadata().ok()?;
        if !metadata.is_dir() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return None;
        }
        ancestors.push(handle);
        let part = parts.next()?;
        directory.push(part);
        if parts.peek().is_none() {
            break;
        }
    }
    let file = OpenOptions::new().read(true)
        .share_mode(FILE_SHARE_READ.0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT.0)
        .open(&directory).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
        return None;
    }
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: the file handle is live and info points to writable storage.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }.ok()?;
    if info.nNumberOfLinks != 1 {
        return None;
    }
    let canonical = directory.canonicalize().ok()?;
    let canonical = canonical.to_str()?.strip_prefix("\\\\?\\")?;
    if !canonical.eq_ignore_ascii_case(program) {
        return None;
    }
    Some((file, ancestors))
}

#[cfg(not(windows))]
fn open_process_file(program: &str) -> Option<(File, Vec<File>)> {
    let path = Path::new(program);
    if path.canonicalize().ok()?.as_path() != path {
        return None;
    }
    Some((File::open(path).ok()?, Vec::new()))
}

#[cfg(windows)]
fn is_windows_binary(path: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use windows::{Win32::Storage::FileSystem::GetBinaryTypeW, core::PCWSTR};
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut kind = u32::MAX;
    // SAFETY: the path is NUL-terminated and the output pointer is writable.
    let result = unsafe { GetBinaryTypeW(PCWSTR(wide.as_ptr()), &mut kind) };
    // SCS_32BIT_BINARY and SCS_64BIT_BINARY exclude DOS, PIF and other hosts.
    result.is_ok() && matches!(kind, 0 | 6)
}

#[cfg(all(not(windows), test))]
fn is_windows_binary(_: &Path) -> bool {
    true
}

#[cfg(all(not(windows), not(test)))]
fn is_windows_binary(_: &Path) -> bool {
    false
}

/// Validate the same open file that remains pinned through execution. This runs
/// on the worker, never while rendering. The original literal is retained.
fn validate_process_file(program: &str) -> ExecResult<LockedExecutable> {
    let error =
        || invalid("Run Program requires an absolute path to an existing Windows executable.");
    if !process_path_syntax(program) {
        return Err(error());
    }
    let (mut file, ancestors) = open_process_file(program).ok_or_else(error)?;
    if !is_windows_binary(Path::new(program)) {
        return Err(error());
    }
    let metadata = file.metadata().map_err(|_| error())?;
    if !metadata.is_file() {
        return Err(error());
    }
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos).map_err(|_| error())?;
    if &dos[..2] != b"MZ" {
        return Err(error());
    }
    let offset = u32::from_le_bytes(dos[0x3c..0x40].try_into().map_err(|_| error())?) as u64;
    // The PE signature and COFF header precede the optional header.
    if offset < 64
        || offset
            .checked_add(26)
            .is_none_or(|end| end > metadata.len())
    {
        return Err(error());
    }
    file.seek(SeekFrom::Start(offset)).map_err(|_| error())?;
    let mut pe = [0u8; 26];
    file.read_exact(&mut pe).map_err(|_| error())?;
    let optional_size = u16::from_le_bytes([pe[20], pe[21]]) as u64;
    let characteristics = u16::from_le_bytes([pe[22], pe[23]]);
    let magic = u16::from_le_bytes([pe[24], pe[25]]);
    if &pe[..4] != b"PE\0\0"
        || optional_size < 2
        || offset
            .checked_add(24 + optional_size)
            .is_none_or(|end| end > metadata.len())
        || characteristics & 0x0002 == 0
        || characteristics & 0x2000 != 0
        || !matches!(magic, 0x010b | 0x020b)
    {
        return Err(error());
    }
    Ok(LockedExecutable { _file: file, _ancestors: ancestors })
}

fn window_mutation(action: &MkAction) -> Option<&MkWindowMatcher> {
    match action {
        MkAction::WindowActivate(payload) => Some(&payload.matcher),
        MkAction::WindowClose(matcher) | MkAction::WindowState { matcher, .. } => Some(matcher),
        MkAction::WindowMoveResize(payload) => Some(&payload.matcher),
        _ => None,
    }
}

pub(super) fn needs_window_backend(item: &MkMacro) -> bool {
    item.steps.iter().any(|step| window_mutation(&step.action).is_some())
}

fn step_is_effect(action: &MkAction) -> bool {
    window_mutation(action).is_some() || matches!(
        action,
        MkAction::Notify(_)
            | MkAction::PlaySound(_)
            | MkAction::OpenFolder(_)
            | MkAction::OpenUrl(_)
            | MkAction::Process(_)
    )
}

fn check_step(step: &MkStep) -> ExecResult {
    let action = &step.action;
    if step_is_effect(action) && !step.enabled {
        return Err(invalid(
            "Disabled effects are unavailable in this editor run profile.",
        ));
    }
    if let Some(matcher) = window_mutation(action) {
        if !matches!(step.on_error, MkErrorPolicy::Stop) {
            return Err(invalid("Window changes require Stop on error."));
        }
        return window_matcher_syntax(matcher);
    }
    match action {
        MkAction::Process(process) if process.wait => Err(invalid(
            "Waiting for a program is unavailable in GPUI playback.",
        )),
        MkAction::Process(process) if !process_path_syntax(&process.program) => Err(invalid(
            "Run Program requires a literal absolute path to a Windows executable.",
        )),
        MkAction::Notify(_)
        | MkAction::PlaySound(_)
        | MkAction::OpenFolder(_)
        | MkAction::OpenUrl(_)
        | MkAction::Process(_)
        | MkAction::Delay(_)
        | MkAction::SetVariable { .. }
        | MkAction::UnsetVariable { .. }
        | MkAction::ImageFind(_)
        | MkAction::OcrFindText(_)
        | MkAction::OcrReadText(_)
        | MkAction::FindPixel(_)
        | MkAction::WaitForVisualChange(_)
        | MkAction::WindowWait(_)
        | MkAction::PixelCheck { .. } => Ok(()),
        _ => Err(invalid(
            "This effectful editor run requires flat steps without calls or input actions.",
        )),
    }
}

/// Cheap editor admission. Filesystem checks and canonical compilation follow on
/// the worker. No subset or callee can acquire effect authority here.
pub(super) fn check(document: &MkMacroDocument, id: u64) -> ExecResult {
    let mut matches = document.macros.iter().filter(|item| item.id == id);
    let Some(root) = matches.next().filter(|item| item.enabled) else {
        return Err(invalid("Select an enabled macro."));
    };
    if matches.next().is_some()
        || !root.signature.outputs.is_empty()
        || !root.steps.iter().any(|step| step.enabled)
    {
        return Err(invalid(
            "Run requires an unambiguous enabled macro without unbound outputs.",
        ));
    }
    let mut has_effect = false;
    for step in &root.steps {
        check_step(step)
            .map_err(|error| error.context("step_id", step.id.to_string()))?;
        has_effect |= step_is_effect(&step.action);
    }
    if !has_effect {
        return Err(invalid("The macro has no editor-only effects."));
    }
    Ok(())
}

pub(super) fn compile(
    document: &MkMacroDocument,
    id: u64,
) -> ExecResult<(MkMacro, MkCompiledProgram, ProcessPins)> {
    check(document, id)?;
    let root = document
        .macros
        .iter()
        .find(|item| item.id == id)
        .ok_or_else(|| invalid("The selected macro is missing."))?;
    let program =
        crate::mkmacro::invocation::compile_invocation_program(document, &MkInvocation::new(id))?;
    let plan = program
        .plan(id)
        .ok_or_else(|| invalid("The selected macro plan is missing."))?;
    let mut pins = ProcessPins::default();
    let mut paths = std::collections::HashSet::new();
    for instruction in plan.instructions.iter() {
        let step = &instruction.step;
        check_step(step)
            .map_err(|error| error.context("step_id", step.id.to_string()))?;
        if let Some(matcher) = window_mutation(&step.action) {
            validate_window_matcher(matcher)
                .map_err(|error| error.context("step_id", step.id.to_string()))?;
        }
        if let MkAction::Process(process) = &step.action
            && paths.insert(process.program.clone())
        {
            let executable = validate_process_file(&process.program)
                .map_err(|error| error.context("step_id", step.id.to_string()))?;
            pins._executables.push(executable);
        }
    }
    Ok((root.clone(), program, pins))
}
