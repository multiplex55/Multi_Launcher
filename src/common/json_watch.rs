use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use once_cell::sync::Lazy;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

type Callback = Arc<Mutex<Box<dyn FnMut() + Send>>>;

/// Handle to a registered JSON file watcher.
/// Dropping the handle removes the associated callback.
#[derive(Debug)]
pub struct JsonWatcher {
    path: PathBuf,
    id: usize,
}

struct WatchEntry {
    #[allow(dead_code)]
    watcher: RecommendedWatcher,
    callbacks: Arc<Mutex<HashMap<usize, Callback>>>,
}

static WATCHERS: Lazy<Mutex<HashMap<PathBuf, WatchEntry>>> =
    Lazy::new(|| Mutex::new(HashMap::new()));
static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

impl Drop for JsonWatcher {
    fn drop(&mut self) {
        if let Ok(mut map) = WATCHERS.lock()
            && let Some(entry) = map.get_mut(&self.path)
        {
            let mut cbs = entry.callbacks.lock().unwrap();
            cbs.remove(&self.id);
            let empty = cbs.is_empty();
            drop(cbs);
            if empty {
                map.remove(&self.path);
            }
        }
    }
}

/// Watch a JSON file and invoke `callback` whenever it changes.
///
/// Returns a handle that must be kept alive for the callbacks to trigger.
pub fn watch_json<F, P>(path: P, callback: F) -> notify::Result<JsonWatcher>
where
    F: FnMut() + Send + 'static,
    P: AsRef<Path>,
{
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let path_buf = normalized_path(path.as_ref());

    let mut map = WATCHERS.lock().unwrap();
    if let Some(entry) = map.get_mut(&path_buf) {
        entry
            .callbacks
            .lock()
            .unwrap()
            .insert(id, Arc::new(Mutex::new(Box::new(callback))));
        return Ok(JsonWatcher { path: path_buf, id });
    }

    let callbacks: Arc<Mutex<HashMap<usize, Callback>>> = Arc::new(Mutex::new(HashMap::new()));
    callbacks
        .lock()
        .unwrap()
        .insert(id, Arc::new(Mutex::new(Box::new(callback))));
    let callbacks_clone = callbacks.clone();
    let target = path_buf.clone();

    #[cfg(test)]
    let release = track_c_json_handler_release(&path_buf);
    #[cfg(test)]
    let release_registration = release.as_ref().map(|sentinel| sentinel.registration());

    let mut watcher = RecommendedWatcher::new(
        move |res: notify::Result<notify::Event>| match res {
            Ok(event) => {
                #[cfg(test)]
                let _keep_handler_release = &release;
                if matches!(
                    event.kind,
                    EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
                ) && event_targets_path(&event, &target, false)
                {
                    #[cfg(windows)]
                    if is_association_store(&target) {
                        settle_replacement(&target, std::thread::sleep);
                    }
                    let target = target.clone();
                    let callbacks = Arc::clone(&callbacks_clone);
                    crate::common::repair_watch::dispatch_or_defer_path(
                        &target,
                        id as u64,
                        move || invoke_callbacks(&callbacks),
                    );
                }
            }
            Err(e) => tracing::error!("watch error: {:?}", e),
        },
        Config::default(),
    )?;

    // Always watch the parent: atomic replacement swaps a sibling temporary
    // file into the target and can detach a watcher registered on the old inode.
    let parent = path_buf.parent().unwrap_or_else(|| Path::new("."));
    watcher.watch(parent, RecursiveMode::NonRecursive)?;

    map.insert(path_buf.clone(), WatchEntry { watcher, callbacks });

    #[cfg(test)]
    if let Some(registration) = release_registration {
        registration.registered();
    }

    Ok(JsonWatcher { path: path_buf, id })
}

#[cfg(windows)]
fn is_association_store(path: &Path) -> bool {
    path.file_name().and_then(|name| name.to_str()).is_some_and(|name| {
        name.eq_ignore_ascii_case(crate::plugins::folders::FOLDERS_FILE)
            || name.eq_ignore_ascii_case(crate::plugins::bookmarks::BOOKMARKS_FILE)
    })
}

// ReplaceFileW can deliver its last rename notification before releasing the
// replacement handle. Wait only on the existing Windows notify thread, never
// in a callback that a repair fence may replay on the caller's thread.
#[cfg(windows)]
fn settle_replacement(path: &Path, mut wait: impl FnMut(std::time::Duration)) {
    use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_LOCK_VIOLATION, ERROR_SHARING_VIOLATION};
    for attempt in 0.. {
        {
            // A repair owns the next dispatch if it already fenced this path.
            // Release each probe's permit before waiting or invoking subscribers.
            let Some(_permit) = crate::common::repair_watch::try_read_path(path) else { return; };
            let Err(error) = std::fs::File::open(path) else { return; };
            if error.kind() != std::io::ErrorKind::NotFound
                && !error.raw_os_error().is_some_and(|code| {
                    [ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_LOCK_VIOLATION]
                        .iter().any(|error| error.0 == code as u32)
                })
            {
                return;
            }
        }
        let Some(delay) = super::atomic_file::replace_retry_delay(attempt) else { return; };
        wait(delay);
    }
}

#[cfg(test)]
fn track_c_json_handler_release(
    path: &Path,
) -> Option<crate::performance::track_c_watcher_lifecycle::HandlerReleaseSentinel> {
    use crate::performance::track_c_watcher_lifecycle::HandlerKind;

    let kind = match path.file_name().and_then(|name| name.to_str())? {
        crate::plugins::folders::FOLDERS_FILE => HandlerKind::JsonFolders,
        crate::plugins::bookmarks::BOOKMARKS_FILE => HandlerKind::JsonBookmarks,
        crate::plugins::todo::TODO_FILE => HandlerKind::JsonTodos,
        "dashboard.json" => HandlerKind::JsonDashboard,
        _ => return None,
    };
    crate::performance::track_c_watcher_lifecycle::capture(kind, path)
}

fn invoke_callbacks(callbacks: &Arc<Mutex<HashMap<usize, Callback>>>) {
    let callbacks = callbacks
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .values()
        .cloned()
        .collect::<Vec<_>>();
    for callback in callbacks {
        if let Ok(mut callback) = callback.lock() {
            callback();
        }
    }
}

pub(crate) fn event_targets_path(
    event: &notify::Event,
    target: &Path,
    target_is_directory: bool,
) -> bool {
    let target = normalized_path(target);
    event.paths.iter().any(|event_path| {
        let event_path = normalized_path(event_path);
        if target_is_directory {
            event_path.starts_with(&target)
        } else {
            event_path == target
        }
    })
}

fn normalized_path(path: &Path) -> PathBuf {
    use std::path::Component;
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if normalized.file_name().is_some() {
                    normalized.pop();
                }
            }
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                normalized.push(component.as_os_str());
            }
        }
    }
    normalized
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    #[test]
    fn entry_removed_when_all_handles_dropped() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("file.json");
        std::fs::write(&path, "{}").unwrap();

        // create two watchers for same file
        let w1 = watch_json(&path, || {}).unwrap();
        let w2 = watch_json(&path, || {}).unwrap();
        let normalized = normalized_path(&path);
        assert!(WATCHERS.lock().unwrap().contains_key(&normalized));

        drop(w1);
        assert!(WATCHERS.lock().unwrap().contains_key(&normalized));
        drop(w2);

        assert!(!WATCHERS.lock().unwrap().contains_key(&normalized));
    }

    #[test]
    fn exact_target_filter_ignores_siblings_and_accepts_atomic_target_path() {
        let dir = tempdir().unwrap();
        let target = dir.path().join("target.json");
        let sibling = dir.path().join("sibling.json");
        let target_event = notify::Event::new(EventKind::Create(notify::event::CreateKind::File))
            .add_path(target.clone());
        let sibling_event =
            notify::Event::new(EventKind::Modify(notify::event::ModifyKind::Any)).add_path(sibling);

        assert!(event_targets_path(&target_event, &target, false));
        assert!(!event_targets_path(&sibling_event, &target, false));
    }

    #[test]
    fn callbacks_are_invoked_without_holding_the_callback_registry_lock() {
        let callbacks: Arc<Mutex<HashMap<usize, Callback>>> = Arc::new(Mutex::new(HashMap::new()));
        let registry = Arc::clone(&callbacks);
        callbacks.lock().unwrap().insert(
            1,
            Arc::new(Mutex::new(Box::new(move || {
                assert!(registry.try_lock().is_ok());
            }))),
        );

        invoke_callbacks(&callbacks);
    }

    #[test]
    fn parent_watcher_observes_atomic_target_replacement() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("target.json");
        std::fs::write(&path, "{}").unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let _watcher = watch_json(&path, move || {
            let _ = tx.send(());
        })
        .unwrap();

        crate::common::persistence::save_json_atomic(&path, &serde_json::json!({"v": 2})).unwrap();

        rx.recv_timeout(std::time::Duration::from_secs(3))
            .expect("atomic replacement should notify the exact target watcher");
    }

    #[cfg(windows)]
    #[test]
    fn association_watcher_retries_an_exclusive_handle_and_yields_to_repair() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = tempdir().unwrap();
        let path = dir.path().join("folders.json");
        assert!(is_association_store(&path));
        assert!(!is_association_store(&dir.path().join("settings.json")));
        std::fs::write(&path, "[]").unwrap();
        let mut exclusive = Some(std::fs::OpenOptions::new().read(true).share_mode(0).open(&path).unwrap());
        let mut waits = 0;
        settle_replacement(&path, |_| {
            waits += 1;
            drop(exclusive.take());
        });
        assert_eq!(waits, 1);

        std::fs::remove_file(&path).unwrap();
        let fence = crate::common::repair_watch::RepairWatchFence::new([path.clone()]).unwrap();
        settle_replacement(&path, |_| panic!("a fenced path must defer without waiting"));
        drop(fence);
        let mut missing_waits = 0;
        settle_replacement(&path, |_| missing_waits += 1);
        assert!(missing_waits > 0);
        assert!(super::super::atomic_file::replace_retry_delay(missing_waits).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn association_watcher_observes_replace_file_with_backup_without_another_write() {
        use windows::Win32::Storage::FileSystem::{REPLACE_FILE_FLAGS, ReplaceFileW};
        use windows::core::HSTRING;
        for store in ["bookmarks.json", "folders.json"] {
            let dir = tempdir().unwrap();
            let path = dir.path().join(store);
            let staged = dir.path().join("staged.json");
            let backup = dir.path().join("prior.json");
            std::fs::write(&path, "[]").unwrap();
            let new = if store == "bookmarks.json" {
                r#"[{"url":"https://new.example"}]"#
            } else {
                r#"[{"path":"C:/new","label":"new"}]"#
            };
            std::fs::write(&staged, new).unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            let watched = path.clone();
            let _watcher = watch_json(&path, move || {
                if std::fs::read_to_string(&watched).is_ok_and(|text| text == new) {
                    let _ = tx.send(());
                }
            }).unwrap();
            // SAFETY: all paths are live, NUL-terminated Windows strings
            // naming distinct files in this test's private directory.
            unsafe {
                ReplaceFileW(
                    &HSTRING::from(path.as_path()), &HSTRING::from(staged.as_path()),
                    &HSTRING::from(backup.as_path()), REPLACE_FILE_FLAGS(0), None, None,
                )
            }.unwrap();
            rx.recv_timeout(std::time::Duration::from_secs(3))
                .unwrap_or_else(|_| panic!("{store}: replacement never became readable to the subscriber"));
            assert_eq!(std::fs::read_to_string(backup).unwrap(), "[]");
        }
    }
}
