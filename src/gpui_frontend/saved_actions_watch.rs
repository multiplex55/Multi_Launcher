//! Exact-path saved Actions updates. The root keeps one dirty signal and one
//! serial reader. Search, Omni and Pinned Commands share the existing publisher.
use super::*;
use multi_launcher::actions::{
    actions_version, read_actions_snapshot, try_publish_actions_version,
};
use multi_launcher::common::persistence::{LoadState, PersistenceError};

#[derive(Default)]
pub(super) struct Watch {
    wake: Arc<HashWakeSignal>,
    serial: Arc<AtomicU64>,
    deferred: bool,
    registration_error: Option<String>,
    read_error: Option<String>,
}

impl Watch {
    pub(super) fn diagnostic(&self) -> Option<&String> {
        self.read_error
            .as_ref()
            .or(self.registration_error.as_ref())
    }

    fn resume(&mut self) {
        if std::mem::take(&mut self.deferred) {
            self.wake.notify();
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        self.wake.close();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Request {
    serial: u64,
    canonical: u64,
    version: u64,
}

#[derive(Debug, PartialEq, Eq)]
enum Admission {
    Defer,
    Reread,
    Accept,
    Echo,
}

impl Request {
    fn capture(root: &RootWindow) -> Self {
        Self {
            serial: root.saved_actions_watch.serial.load(Ordering::Acquire),
            canonical: root.search_catalog.canonical_revision,
            version: actions_version(),
        }
    }

    fn admission(self, current: Self, pending: bool, unchanged: bool) -> Admission {
        if pending {
            Admission::Defer
        } else if self != current {
            Admission::Reread
        } else if unchanged {
            Admission::Echo
        } else {
            Admission::Accept
        }
    }
}

enum Reload {
    Missing,
    Catalog {
        version: u64,
        rows: Vec<Action>,
        verified_folders: Vec<Action>,
    },
}

fn read_catalog(path: &std::path::Path) -> Result<Reload, PersistenceError> {
    let (version, loaded) = read_actions_snapshot(path)?;
    let rows = match loaded {
        LoadState::Missing => return Ok(Reload::Missing),
        LoadState::Empty => Vec::new(),
        LoadState::Loaded(rows) => rows,
    };
    let verified_folders = saved_folder::verified_actions(&rows);
    Ok(Reload::Catalog {
        version,
        rows,
        verified_folders,
    })
}

impl RootWindow {
    pub(super) fn start_saved_actions_watch(&self, cx: &mut Context<Self>) {
        let path = self.app_data_root.path().join(add_action::ACTIONS_FILE);
        let wake = self.saved_actions_watch.wake.clone();
        let serial = self.saved_actions_watch.serial.clone();
        let root = cx.entity().downgrade();
        cx.spawn(async move |_, cx| {
            let target = path.clone();
            let callback = wake.clone();
            let registered = cx
                .background_executor()
                .spawn(async move {
                    multi_launcher::common::json_watch::watch_json(target, move || {
                        serial.fetch_add(1, Ordering::AcqRel);
                        callback.notify();
                    })
                })
                .await;
            // Keep the subscription on this root's receiver until teardown.
            // Install before catch-up so no startup-to-subscription gap remains.
            let _subscription = match registered {
                Ok(subscription) => Some(subscription),
                Err(error) => {
                    if root
                        .update(cx, |root, cx| {
                            root.saved_actions_watch.registration_error =
                                Some(format!("Could not watch saved actions: {error}"));
                            cx.notify();
                        })
                        .is_err()
                    {
                        return;
                    }
                    None
                }
            };
            wake.notify();
            while wake.wait().await {
                let Ok(request) = root.update(cx, |root, _| {
                    if root.app_editor.operation_pending() {
                        root.saved_actions_watch.deferred = true;
                        None
                    } else {
                        Some(Request::capture(root))
                    }
                }) else {
                    break;
                };
                let Some(request) = request else { continue };
                let target = path.clone();
                let mut result = cx
                    .background_executor()
                    .spawn(async move { read_catalog(&target) })
                    .await;
                // watch_json defers notifications under the repair fence. A
                // repair can also begin between delivery and the worker read.
                // Retry a transient refusal once, never malformed content.
                if matches!(result, Err(PersistenceError::Read { .. })) {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(50))
                        .await;
                    let target = path.clone();
                    result = cx
                        .background_executor()
                        .spawn(async move { read_catalog(&target) })
                        .await;
                }
                if root
                    .update(cx, |root, cx| {
                        root.accept_saved_actions_read(request, result, cx);
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn resume_saved_actions_watch(&mut self) {
        if !self.app_editor.operation_pending() {
            self.saved_actions_watch.resume();
        }
    }

    fn accept_saved_actions_read(
        &mut self,
        request: Request,
        result: Result<Reload, PersistenceError>,
        cx: &mut Context<Self>,
    ) {
        if self.restart_admission.is_fenced() {
            return;
        }
        let unchanged = matches!(&result, Ok(Reload::Catalog {rows,..}) if self.search_catalog.canonical_saved.as_ref() == rows.as_slice());
        match request.admission(
            Request::capture(self),
            self.app_editor.operation_pending(),
            unchanged,
        ) {
            Admission::Defer => {
                self.saved_actions_watch.deferred = true;
                return;
            }
            Admission::Reread => {
                self.saved_actions_watch.wake.notify();
                return;
            }
            Admission::Echo => {
                if self.saved_actions_watch.read_error.take().is_some() {
                    cx.notify();
                }
                return;
            }
            Admission::Accept => {}
        }
        let error = match result {
            Ok(Reload::Missing)
                if request.serial == 0 && self.search_catalog.canonical_saved.is_empty() =>
            {
                None
            }
            Ok(Reload::Missing) => {
                Some("Saved actions file was removed. Keeping the last loaded actions.".to_owned())
            }
            Err(error) => Some(format!("Could not reload saved actions: {error}")),
            Ok(Reload::Catalog {
                version,
                rows,
                verified_folders,
            }) => {
                if version != request.version {
                    self.saved_actions_watch.wake.notify();
                    return;
                }
                let Some(version) = try_publish_actions_version(version) else {
                    self.saved_actions_watch.wake.notify();
                    return;
                };
                self.app_editor.adopt_watched_actions(&rows, version);
                self.publish_saved_search_actions(rows, verified_folders, cx);
                cx.notify();
                None
            }
        };
        if self.saved_actions_watch.read_error != error {
            self.saved_actions_watch.read_error = error;
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Admission, Reload, Request, read_catalog};
    use multi_launcher::common::persistence::PersistenceError;

    #[test]
    fn saved_actions_watch_local_echo_waits_for_the_writer_then_stays_equal() {
        // The transaction has committed, but finish_write has not published
        // the new rows or retired the draft yet.
        let echo = Request {
            serial: 7,
            canonical: 13,
            version: 41,
        };
        assert_eq!(echo.admission(echo, true, false), Admission::Defer);
        let published = Request {
            canonical: 14,
            ..echo
        };
        assert_eq!(echo.admission(published, false, true), Admission::Reread);
        assert_eq!(published.admission(published, false, true), Admission::Echo);
        assert_eq!(
            published.admission(published, false, false),
            Admission::Accept
        );
    }

    #[test]
    fn saved_actions_watch_rejects_a_superseded_read_before_publication() {
        let read = Request {
            serial: 7,
            canonical: 13,
            version: 40,
        };
        for current in [
            Request {
                version: 41,
                ..read
            },
            Request { serial: 8, ..read },
            Request {
                canonical: 14,
                ..read
            },
        ] {
            assert_eq!(read.admission(current, false, false), Admission::Reread);
            assert_eq!(read.admission(current, true, false), Admission::Defer);
        }
    }

    #[test]
    fn saved_actions_watch_distinguishes_missing_invalid_and_both_empty_forms() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("actions.json");
        assert!(matches!(read_catalog(&path), Ok(Reload::Missing)));
        std::fs::write(&path, b"{").unwrap();
        assert!(matches!(
            read_catalog(&path),
            Err(PersistenceError::MalformedJson { .. })
        ));
        for bytes in ["", "[]"] {
            std::fs::write(&path, bytes).unwrap();
            assert!(matches!(read_catalog(&path), Ok(Reload::Catalog{rows,..}) if rows.is_empty()));
        }
        std::fs::write(
            &path,
            r#"[{"label":"Jade","desc":"witness","action":"hash:open","args":" exact "}]"#,
        )
        .unwrap();
        let Ok(Reload::Catalog { rows, .. }) = read_catalog(&path) else {
            panic!()
        };
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].args.as_deref(), Some(" exact "));
    }
}
