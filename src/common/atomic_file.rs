use anyhow::{Context, Result};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn save_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    save_atomic_with_replace(path, bytes, replace_existing)
}

/// Atomically replace a destination only while its owner's admission remains current.
pub fn save_atomic_if(path: &Path, bytes: &[u8], is_current: impl Fn() -> bool) -> Result<()> {
    save_atomic_with_replace(path, bytes, |source, destination| {
        replace_existing_if(source, destination, &is_current)
    })
}

/// Inspect the flushed staging file before publication. Returning its identity
/// avoids a second lookup of a destination that another writer may have replaced.
pub(crate) fn save_atomic_inspected<T>(
    path: &Path,
    bytes: &[u8],
    allow_replace: bool,
    inspect: impl FnOnce(&Path) -> Result<T>,
    current: impl Fn(&Path, &T) -> bool,
) -> Result<T> {
    save_atomic_with_policy(path, bytes, true, |source, destination| {
        let staged = inspect(source)?;
        let check = || current(source, &staged);
        if allow_replace {
            replace_existing_if(source, destination, check)?;
        } else {
            #[cfg(windows)]
            move_with_policy(source, destination, true, false, check)?;
            #[cfg(not(windows))]
            {
                if !check() {
                    anyhow::bail!("atomic save request was superseded");
                }
                // A plain rename would overwrite a file created after the picker.
                fs::hard_link(source, destination)?;
                let _ = fs::remove_file(source);
            }
        }
        Ok(staged)
    })
}

/// Atomically replace high-frequency, replaceable state without forcing the
/// file or rename through stable storage before returning.
///
/// This preserves the previous destination across partial writes and replace
/// failures, while deliberately avoiding the `sync_all` and Windows
/// write-through cost reserved for critical user-authored data.
pub fn save_atomic_replaceable(path: &Path, bytes: &[u8]) -> Result<()> {
    save_atomic_with_policy(path, bytes, false, replace_existing_replaceable)
}

/// Replaceable write with an authority check immediately before each rename attempt.
pub fn save_atomic_replaceable_if(path: &Path, bytes: &[u8], is_current: impl Fn() -> bool) -> Result<()> {
    save_atomic_with_policy(path, bytes, false, |source, destination| replace_existing_replaceable_if(source, destination, &is_current))
}

fn save_atomic_with_replace(
    path: &Path,
    bytes: &[u8],
    replace: impl FnOnce(&Path, &Path) -> Result<()>,
) -> Result<()> {
    save_atomic_with_policy(path, bytes, true, replace)
}

fn save_atomic_with_policy<T>(
    path: &Path,
    bytes: &[u8],
    durable: bool,
    replace: impl FnOnce(&Path, &Path) -> Result<T>,
) -> Result<T> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(dir)?;
    let name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("config");
    let tmp = unique_path(dir, &format!(".{name}.tmp"));
    // Never clean up a competing writer's file if exclusive creation fails.
    let mut file = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let res = (|| -> Result<T> {
        file.write_all(bytes)?;
        file.flush()?;
        if durable {
            file.sync_all()?;
        }
        drop(file);
        replace(&tmp, path)
    })();
    if res.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    res
}

pub(crate) fn backup_leaf(path: &Path, reason: &str, index: u32) -> String {
    let stem = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("config");
    let ts = timestamp();
    let suffix = if index == 0 { String::new() } else { format!("-{index}") };
    format!("{stem}.{reason}.{ts}{suffix}.bak")
}

pub fn backup_file(path: &Path, reason: &str) -> Result<Option<PathBuf>> {
    if !path.exists() {
        return Ok(None);
    }
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    for i in 0..1000u32 {
        let backup = dir.join(backup_leaf(path, reason, i));
        match fs::hard_link(path, &backup) {
            Ok(()) => return Ok(Some(backup)),
            Err(_) => {
                if !backup.exists() {
                    fs::copy(path, &backup)
                        .with_context(|| format!("backup {}", path.display()))?;
                    return Ok(Some(backup));
                }
            }
        }
    }
    anyhow::bail!(
        "unable to create collision-safe backup for {}",
        path.display()
    )
}

fn unique_path(dir: &Path, prefix: &str) -> PathBuf {
    for i in 0..1000u32 {
        let p = dir.join(format!("{prefix}.{}.{}", timestamp(), i));
        if !p.exists() {
            return p;
        }
    }
    dir.join(format!("{prefix}.{}.fallback", timestamp()))
}

fn timestamp() -> String {
    let d = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}{:09}", d.as_secs(), d.subsec_nanos())
}

#[cfg(windows)]
fn replace_existing(src: &Path, dst: &Path) -> Result<()> {
    replace_existing_with_flags(src, dst, true, || true)
}

#[cfg(windows)]
fn replace_existing_replaceable(src: &Path, dst: &Path) -> Result<()> {
    replace_existing_with_flags(src, dst, false, || true)
}

#[cfg(windows)]
fn replace_existing_if(src: &Path, dst: &Path, is_current: impl Fn() -> bool) -> Result<()> {
    replace_existing_with_flags(src, dst, true, is_current)
}

#[cfg(windows)]
fn replace_existing_replaceable_if(src: &Path, dst: &Path, is_current: impl Fn() -> bool) -> Result<()> {
    replace_existing_with_flags(src, dst, false, is_current)
}
#[cfg(not(windows))]
fn replace_existing_replaceable_if(src: &Path, dst: &Path, is_current: impl Fn() -> bool) -> Result<()> {
    if !is_current() { anyhow::bail!("atomic save request was superseded"); }
    replace_existing_replaceable(src, dst)
}

#[cfg(windows)]
fn move_file_path(path: &Path) -> Result<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Component, Prefix};

    // Resolve relative names against the current directory before measuring.
    // Unlike canonicalize(), absolute() does not resolve symlinks.
    let absolute = std::path::absolute(path)
        .with_context(|| format!("resolve Windows path {}", path.display()))?;
    let name: Vec<_> = absolute.as_os_str().encode_wide().collect();
    const MAX_PATH_WITH_NUL: usize = 260;
    let (prefix, skip) = if name.len() + 1 >= MAX_PATH_WITH_NUL {
        match absolute.components().next() {
            Some(Component::Prefix(prefix)) => match prefix.kind() {
                Prefix::Disk(_) => (r"\\?\", 0),
                Prefix::UNC(..) => (r"\\?\UNC\", 2),
                _ => ("", 0),
            },
            None | Some(_) => ("", 0),
        }
    } else {
        ("", 0)
    };
    Ok(prefix.encode_utf16().chain(name.into_iter().skip(skip)).chain(Some(0)).collect())
}

#[cfg(windows)]
fn replace_existing_with_flags(src: &Path, dst: &Path, write_through: bool, is_current: impl Fn() -> bool) -> Result<()> {
    move_with_policy(src, dst, write_through, true, is_current)
}

#[cfg(windows)]
fn move_with_policy(
    src: &Path,
    dst: &Path,
    write_through: bool,
    allow_replace: bool,
    is_current: impl Fn() -> bool,
) -> Result<()> {
    use windows::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    use windows::core::PCWSTR;
    let s = move_file_path(src)?;
    let d = move_file_path(dst)?;
    let mut attempt = 0;
    loop {
        let flags = if !allow_replace {
            MOVEFILE_WRITE_THROUGH
        } else if write_through {
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH
        } else {
            MOVEFILE_REPLACE_EXISTING
        };
        if !is_current() {
            anyhow::bail!("atomic save request was superseded");
        }
        match unsafe { MoveFileExW(PCWSTR(s.as_ptr()), PCWSTR(d.as_ptr()), flags) } {
            Ok(()) => return Ok(()),
            Err(error) => {
                // File-system watchers, virus scanners, and indexers can briefly hold the
                // destination without delete sharing. MoveFileExW then reports access denied
                // (5) or a sharing violation (32), even though the same atomic replacement
                // succeeds as soon as that handle is released.
                let transient = matches!(error.code().0 as u32, 0x8007_0005 | 0x8007_0020);
                let Some(delay) = transient.then(|| replace_retry_delay(attempt)).flatten() else {
                    return Err(error).with_context(|| {
                        format!(
                            "replace {} with {} using MoveFileExW",
                            dst.display(),
                            src.display()
                        )
                    });
                };
                std::thread::sleep(delay);
                attempt += 1;
            }
        }
    }
}

/// A short bounded retry window handles transient Windows file sharing without
/// turning a genuine permissions failure into a long application stall.
#[cfg(any(windows, test))]
pub(super) fn replace_retry_delay(attempt: u32) -> Option<std::time::Duration> {
    const DELAYS_MS: [u64; 6] = [5, 10, 20, 40, 80, 160];
    DELAYS_MS
        .get(attempt as usize)
        .copied()
        .map(std::time::Duration::from_millis)
}

#[cfg(not(windows))]
fn replace_existing(src: &Path, dst: &Path) -> Result<()> {
    fs::rename(src, dst).map_err(Into::into)
}

#[cfg(not(windows))]
fn replace_existing_if(src: &Path, dst: &Path, is_current: impl Fn() -> bool) -> Result<()> {
    if !is_current() {
        anyhow::bail!("atomic save request was superseded");
    }
    replace_existing(src, dst)
}

#[cfg(not(windows))]
fn replace_existing_replaceable(src: &Path, dst: &Path) -> Result<()> {
    replace_existing(src, dst)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspected_save_checks_after_flush_and_will_not_clobber_a_late_arrival() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.txt");
        let result = save_atomic_inspected(
            &path,
            b"staged",
            false,
            |staged| {
                assert_eq!(fs::read(staged)?, b"staged");
                fs::write(&path, b"other writer")?;
                Ok(())
            },
            |_, _| true,
        );
        assert!(result.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"other writer");
        let denied = save_atomic_inspected(
            &path,
            b"replacement",
            true,
            |staged| Ok(fs::read(staged)?),
            |_, bytes| {
                assert_eq!(bytes, b"replacement");
                false
            },
        );
        assert!(denied.is_err());
        assert_eq!(fs::read(&path).unwrap(), b"other writer");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn windows_atomic_replace_handles_long_relative_temp_path() {
        use std::os::windows::ffi::OsStrExt;
        use std::process::Command;
        const CHILD: &str = "MULTI_LAUNCHER_TEST_ATOMIC_LONG_RELATIVE_PATH";

        if std::env::var_os(CHILD).is_some() {
            let target = Path::new("settings.json");
            let temporary = PathBuf::from(format!(".settings.json.tmp.{}.0", timestamp()));
            let absolute = std::path::absolute(&temporary).unwrap();
            assert!(absolute.as_os_str().encode_wide().count() >= 260);
            let wide = move_file_path(&temporary).unwrap();
            assert!(wide.starts_with(&r"\\?\".encode_utf16().collect::<Vec<_>>()));

            fs::write(target, b"original").unwrap();
            save_atomic(target, b"durable").unwrap();
            assert_eq!(fs::read(target).unwrap(), b"durable");
            save_atomic_replaceable_if(target, b"replaceable", || true).unwrap();
            assert_eq!(fs::read(target).unwrap(), b"replaceable");
            return;
        }

        // Keep the subprocess working directory below MAX_PATH. Only the
        // generated temporary basename needs extended-length handling.
        let dir = tempfile::tempdir().unwrap();
        let base = std::path::absolute(dir.path()).unwrap();
        let base_length = base.as_os_str().encode_wide().count();
        let cwd = if base_length < 242 {
            base.join(format!("資料{}", "x".repeat(242usize.saturating_sub(base_length + 3))))
        } else {
            base
        };
        fs::create_dir_all(&cwd).unwrap();
        let test_module = module_path!().split_once("::").unwrap().1;
        let test_name = format!("{test_module}::windows_atomic_replace_handles_long_relative_temp_path");
        let output = Command::new(std::env::current_exe().unwrap())
            .current_dir(&cwd)
            .env(CHILD, "1")
            .args(["--exact", &test_name, "--nocapture"])
            .output()
            .unwrap();
        assert!(output.status.success(), "{}\n{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
        assert_eq!(fs::read(cwd.join("settings.json")).unwrap(), b"replaceable");
    }

    #[cfg(windows)]
    #[test]
    fn windows_atomic_replace_preserves_verbatim_and_encodes_long_unc_paths() {
        let wide_text = |path: &Path| {
            let wide = move_file_path(path).unwrap();
            assert_eq!(wide.last(), Some(&0));
            String::from_utf16(&wide[..wide.len() - 1]).unwrap()
        };
        let tail = format!("{}\\設定.json", "x".repeat(248));
        let unc = format!(r"\\server\share\{tail}");
        let verbatim_unc = format!(r"\\?\UNC\server\share\{tail}");
        assert_eq!(wide_text(Path::new(&unc)), verbatim_unc);
        assert_eq!(wide_text(Path::new(&verbatim_unc)), verbatim_unc);
        let local = format!(r"C:\{tail}");
        let verbatim_local = format!(r"\\?\{local}");
        assert_eq!(wide_text(Path::new(&local)), verbatim_local);
        let unnormalized = format!("C:/ignored/../{}", tail.replace('\\', "/"));
        assert_eq!(wide_text(Path::new(&unnormalized)), verbatim_local);
        assert_eq!(wide_text(Path::new(&verbatim_local)), verbatim_local);
        assert_eq!(wide_text(Path::new(r"C:\設定.json")), r"C:\設定.json");
    }

    #[cfg(windows)]
    #[test]
    fn guarded_atomic_replace_rechecks_authority_before_retry() {
        use std::os::windows::fs::OpenOptionsExt;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("guarded.xml");
        fs::write(&target, b"original").unwrap();
        let lock = OpenOptions::new().read(true).share_mode(0).open(&target).unwrap();
        let checks = AtomicUsize::new(0);
        let result = save_atomic_if(&target, b"replacement", || {
            checks.fetch_add(1, Ordering::SeqCst) == 0
        });
        assert!(result.is_err());
        assert_eq!(checks.load(Ordering::SeqCst), 2);
        drop(lock);
        assert_eq!(fs::read(&target).unwrap(), b"original");
    }

    #[test]
    fn save_atomic_failed_replace_preserves_existing_destination_and_removes_temp() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("note.md");
        fs::write(&dest, b"original markdown").expect("write existing destination");

        let result = save_atomic_with_replace(&dest, b"updated markdown", |_tmp, _dst| {
            anyhow::bail!("deterministic replace failure")
        });

        assert!(result.is_err());
        assert_eq!(
            fs::read(&dest).expect("read destination"),
            b"original markdown"
        );
        let temp_entries: Vec<_> = fs::read_dir(dir.path())
            .expect("read notes dir")
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with(".note.md.tmp."))
            })
            .collect();
        assert!(
            temp_entries.is_empty(),
            "temporary files should be removed after a failed replace: {temp_entries:?}"
        );
    }

    #[test]
    fn replaceable_atomic_failed_replace_preserves_existing_destination_and_removes_temp() {
        let dir = tempfile::tempdir().expect("tempdir");
        let dest = dir.path().join("history.json");
        fs::write(&dest, b"original history").expect("write existing destination");

        let result: Result<()> = save_atomic_with_policy(&dest, b"updated history", false, |_tmp, _dst| {
            anyhow::bail!("deterministic replace failure")
        });

        assert!(result.is_err());
        assert_eq!(fs::read(&dest).unwrap(), b"original history");
        assert!(
            fs::read_dir(dir.path())
                .unwrap()
                .filter_map(Result::ok)
                .all(|entry| !entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(".history.json.tmp."))
        );
    }

    #[test]
    fn windows_replace_retry_schedule_is_short_and_bounded() {
        assert_eq!(
            replace_retry_delay(0),
            Some(std::time::Duration::from_millis(5))
        );
        assert_eq!(
            replace_retry_delay(5),
            Some(std::time::Duration::from_millis(160))
        );
        assert_eq!(replace_retry_delay(6), None);
    }
}
