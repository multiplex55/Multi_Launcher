//! Checked profile-scoped Calendar snapshots for non-egui frontends.
use super::*;
use notify::{Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

fn relevant_event(
    event: &notify::Event,
    target: &std::path::Path,
    directory: &std::path::Path,
) -> bool {
    event.need_rescan()
        || (matches!(
            event.kind,
            EventKind::Modify(_) | EventKind::Create(_) | EventKind::Remove(_)
        ) && (crate::common::json_watch::event_targets_path(event, target, false)
            || crate::common::json_watch::event_targets_path(event, directory, false)))
}

#[derive(Clone, Debug)]
pub struct CheckedCalendarSnapshot {
    pub events: Arc<[CalendarEvent]>,
    pub revision: u64,
    pub status: Option<String>,
    pub actionable: bool,
    source: Option<Arc<Vec<u8>>>,
}

pub struct CheckedCalendarOwner {
    events_path: PathBuf,
    state_path: PathBuf,
    active: AtomicBool,
    seen_loaded: AtomicBool,
    snapshot: RwLock<Arc<CheckedCalendarSnapshot>>,
    watcher: Mutex<Option<RecommendedWatcher>>,
    callback_gate: Mutex<()>,
    operation_gate: Mutex<()>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

impl CheckedCalendarOwner {
    /// Start on a worker. The profile root is watched recursively so an absent
    /// calendar directory can appear without creating it during startup.
    pub fn start(
        root: &crate::platform::app_data::AppDataRoot,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> anyhow::Result<Arc<Self>> {
        let owner = Arc::new(Self {
            events_path: root.path().join(CALENDAR_EVENTS_FILE),
            state_path: root.path().join(CALENDAR_STATE_FILE),
            active: AtomicBool::new(true),
            seen_loaded: AtomicBool::new(false),
            snapshot: RwLock::new(Arc::new(CheckedCalendarSnapshot {
                events: Arc::from([]),
                revision: 0,
                status: None,
                actionable: false,
                source: None,
            })),
            watcher: Mutex::new(None),
            callback_gate: Mutex::new(()),
            operation_gate: Mutex::new(()),
            wake,
        });
        let weak = Arc::downgrade(&owner);
        let target = owner.events_path.clone();
        let directory = target
            .parent()
            .expect("calendar path has parent")
            .to_path_buf();
        let watch_id = (1_u64 << 62) | crate::common::repair_watch::new_subscriber_id();
        let mut watcher = RecommendedWatcher::new(
            move |event: notify::Result<notify::Event>| {
                let event = match event {
                    Ok(event) => event,
                    Err(error) => {
                        if let Some(owner) = weak.upgrade() {
                            let _gate = owner
                                .callback_gate
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner);
                            owner.watcher_error(error.to_string());
                        }
                        return;
                    }
                };
                if !relevant_event(&event, &target, &directory) {
                    return;
                }
                let target = target.clone();
                let weak = weak.clone();
                crate::common::repair_watch::dispatch_or_defer_path(&target, watch_id, move || {
                    if let Some(owner) = weak.upgrade() {
                        let _gate = owner
                            .callback_gate
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        owner.refresh_admitted();
                    }
                });
            },
            Config::default(),
        )?;
        watcher.watch(root.path(), RecursiveMode::Recursive)?;
        *owner
            .watcher
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(watcher);
        owner.refresh()?;
        Ok(owner)
    }

    pub fn snapshot(&self) -> Arc<CheckedCalendarSnapshot> {
        self.snapshot
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    pub fn refresh(&self) -> anyhow::Result<()> {
        let _permit = crate::common::repair_watch::require_path_read(&self.events_path)?;
        let _gate = self
            .callback_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        self.refresh_admitted();
        Ok(())
    }

    /// Check a displayed snapshot against the canonical file on a worker.
    pub fn snapshot_is_current(&self, snapshot: &Arc<CheckedCalendarSnapshot>) -> bool {
        let _operation = self
            .operation_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Ok(_permit) = crate::common::repair_watch::require_path_read(&self.events_path) else {
            return false;
        };
        let _transaction = calendar_event_transaction_guard();
        self.matches_disk_locked(snapshot)
    }

    /// Final admission after a worker preflight. Do not queue behind a writer
    /// on the UI thread. The dispatch must not re-enter Calendar transactions.
    pub fn dispatch_if_current(
        &self,
        snapshot: &Arc<CheckedCalendarSnapshot>,
        dispatch: impl FnOnce(),
    ) -> bool {
        let Ok(_operation) = self.operation_gate.try_lock() else { return false; };
        let Some(_permit) = crate::common::repair_watch::try_read_path(&self.events_path) else {
            return false;
        };
        let Ok(_transaction) = CALENDAR_EVENT_TRANSACTION.try_lock() else { return false; };
        if !self.matches_disk_locked(snapshot) {
            return false;
        }
        dispatch();
        true
    }

    fn matches_disk_locked(&self, snapshot: &Arc<CheckedCalendarSnapshot>) -> bool {
        if !self.active.load(Ordering::Acquire)
            || !snapshot.actionable
            || !Arc::ptr_eq(&self.snapshot(), snapshot)
        {
            return false;
        }
        let source = match std::fs::read(&self.events_path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(_) => return false,
        };
        source.as_ref() == snapshot.source.as_deref()
            && self.active.load(Ordering::Acquire)
            && Arc::ptr_eq(&self.snapshot(), snapshot)
    }

    fn watcher_error(&self, error: String) {
        if !self.active.load(Ordering::Acquire) {
            return;
        }
        let _transaction = calendar_event_transaction_guard();
        if !self.active.load(Ordering::Acquire) {
            return;
        }
        let previous = self.snapshot();
        let status = Some(format!("Calendar watcher failed: {error}"));
        if previous.status == status && !previous.actionable {
            return;
        }
        *self
            .snapshot
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) =
            Arc::new(CheckedCalendarSnapshot {
                events: previous.events.clone(),
                revision: previous.revision.wrapping_add(1).max(1),
                status,
                actionable: false,
                source: previous.source.clone(),
            });
        (self.wake)();
    }

    fn refresh_admitted(&self) {
        if !self.active.load(Ordering::Acquire) {
            return;
        }
        let _transaction = calendar_event_transaction_guard();
        if !self.active.load(Ordering::Acquire) {
            return;
        }
        let previous = self.snapshot();
        let (events, status, actionable, source) = match load_events_with_bytes(&self.events_path) {
            Ok((LoadState::Missing, _)) if self.seen_loaded.load(Ordering::Acquire) => (
                previous.events.clone(),
                Some("Calendar events file is missing; retaining last-good events.".to_owned()),
                false,
                previous.source.clone(),
            ),
            Ok((LoadState::Missing, _)) => (Arc::from([]), None, true, None),
            Ok((LoadState::Empty, source)) => {
                self.seen_loaded.store(true, Ordering::Release);
                (Arc::from([]), None, true, source.map(Arc::new))
            }
            Ok((LoadState::Loaded(events), source)) => {
                self.seen_loaded.store(true, Ordering::Release);
                (Arc::from(events), None, true, source.map(Arc::new))
            }
            Err(error) => (
                previous.events.clone(),
                Some(error.to_string()),
                false,
                previous.source.clone(),
            ),
        };
        if previous.events.as_ref() == events.as_ref()
            && previous.status == status
            && previous.actionable == actionable
            && previous.source == source
        {
            return;
        }
        let next = Arc::new(CheckedCalendarSnapshot {
            events,
            revision: previous.revision.wrapping_add(1).max(1),
            status,
            actionable,
            source,
        });
        *self
            .snapshot
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = next;
        (self.wake)();
    }

    /// Update only stock Calendar state, under the shared state transaction and
    /// with exact snapshot, disk preimage and caller authority at replacement.
    pub fn write_state_if_current(
        &self,
        snapshot: &Arc<CheckedCalendarSnapshot>,
        day: NaiveDate,
        now: NaiveDateTime,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        let _operation = self
            .operation_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let _events_permit = crate::common::repair_watch::require_path_read(&self.events_path)?;
        let _permit = crate::common::repair_watch::require_path_read(&self.state_path)?;
        // Lock order: owner operation -> repair permits -> events -> state.
        // Keep both transactions through publication: an event writer must
        // not invalidate the checked preimage between admission and rename.
        let _events_transaction = calendar_event_transaction_guard();
        let _state_transaction = CALENDAR_STATE_TRANSACTION
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let valid = || {
            self.active.load(Ordering::Acquire)
                && snapshot.actionable
                && Arc::ptr_eq(&self.snapshot(), snapshot)
                && current()
        };
        anyhow::ensure!(valid(), "Calendar request is no longer current");
        let original = match std::fs::read(&self.state_path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let mut state: CalendarState = match original.as_ref() {
            None => CalendarState::default(),
            Some(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => CalendarState::default(),
            Some(bytes) => serde_json::from_slice(bytes)?,
        };
        state.last_opened = Some(now);
        state.last_viewed_day = Some(day);
        let bytes = serde_json::to_vec_pretty(&state)?;
        let still_current = || {
            let live = match std::fs::read(&self.state_path) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => return false,
            };
            let events = match std::fs::read(&self.events_path) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => return false,
            };
            live == original && events.as_ref() == snapshot.source.as_deref() && valid()
        };
        if original.is_none() {
            Self::create_checked(&self.state_path, &bytes, still_current)
        } else {
            crate::common::atomic_file::save_atomic_replaceable_if(&self.state_path, &bytes, still_current)
        }
    }

    /// Dashboard quick-add. Never initialize from last-good data after a read
    /// failure, or overwrite a newer external revision with the painted one.
    pub fn add_if_current(
        &self,
        snapshot: &Arc<CheckedCalendarSnapshot>,
        request: CalendarAddRequest,
        now: NaiveDateTime,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        let _operation = self.operation_gate.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _permit = crate::common::repair_watch::require_path_read(&self.events_path)?;
        let _callback = self.callback_gate.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let transaction = calendar_event_transaction_guard();
        let valid = || self.active.load(Ordering::Acquire)
            && snapshot.actionable
            && Arc::ptr_eq(&self.snapshot(), snapshot)
            && current();
        anyhow::ensure!(valid(), "Calendar request is no longer current");
        let event = event_from_request(request, now);
        anyhow::ensure!(!snapshot.events.iter().any(|row| row.id == event.id), "Duplicate Calendar event ID");
        // Append to the validated array rather than reserializing existing
        // events: extension fields and original timestamps must survive.
        let mut bytes = snapshot.source.as_deref().cloned().unwrap_or_default();
        if let Some(end) = bytes.iter().rposition(|byte| !byte.is_ascii_whitespace()) {
            anyhow::ensure!(bytes[end] == b']', "Expected a Calendar event array");
            bytes.truncate(end);
            if !snapshot.events.is_empty() {
                bytes.push(b',');
            }
        } else {
            bytes.push(b'[');
        }
        serde_json::to_writer(&mut bytes, &event)?;
        bytes.push(b']');
        let still_current = || {
            let live = match std::fs::read(&self.events_path) {
                Ok(bytes) => Some(bytes),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                Err(_) => return false,
            };
            live.as_ref() == snapshot.source.as_deref() && valid()
        };
        if snapshot.source.is_none() {
            Self::create_checked(&self.events_path, &bytes, still_current)?;
        } else {
            crate::common::atomic_file::save_atomic_if(&self.events_path, &bytes, still_current)?;
        }
        drop(transaction);
        self.refresh_admitted();
        Ok(())
    }

    /// Commit an ordinary editor operation against the exact displayed file.
    /// The callback is an authority check and must not re-enter Calendar.
    pub fn mutate_if_current(
        &self,
        snapshot: &Arc<CheckedCalendarSnapshot>,
        mutation: CalendarMutation,
        now: NaiveDateTime,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<Option<String>> {
        let _operation = self.operation_gate.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let _permit = crate::common::repair_watch::require_path_read(&self.events_path)?;
        let _callback = self.callback_gate.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let transaction = calendar_event_transaction_guard();
        let valid = || self.active.load(Ordering::Acquire)
            && snapshot.actionable && Arc::ptr_eq(&self.snapshot(), snapshot) && current();
        anyhow::ensure!(valid(), "Calendar request is no longer current");
        anyhow::ensure!(self.matches_disk_locked(snapshot), "Calendar file changed while the editor was open");
        let source_id = match &mutation {
            CalendarMutation::Create(_) => None,
            CalendarMutation::Edit { occurrence, .. } | CalendarMutation::Delete { occurrence, .. }
            | CalendarMutation::Snooze { occurrence, .. }
            | CalendarMutation::Duplicate { occurrence } => Some(occurrence.source_event_id.clone()),
        };
        let mut ids = HashSet::new();
        anyhow::ensure!(snapshot.events.iter().all(|event| ids.insert(event.id.as_str())),
            "Calendar contains duplicate event IDs");
        let mut events = snapshot.events.to_vec();
        let result = mutation.apply(&mut events, now)?;
        let raw: Vec<serde_json::Value> = match snapshot.source.as_deref() {
            None => Vec::new(),
            Some(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => Vec::new(),
            Some(bytes) => serde_json::from_slice(bytes)?,
        };
        anyhow::ensure!(raw.len() == snapshot.events.len(), "Calendar source is inconsistent");
        let mut output = Vec::with_capacity(events.len());
        for event in &events {
            let original = snapshot.events.iter().position(|old| old.id == event.id);
            if let Some(index) = original {
                if snapshot.events[index] == *event {
                    output.push(raw[index].clone());
                } else {
                    let mut value = raw[index].clone();
                    update_calendar_record(&mut value, &snapshot.events[index], event)?;
                    output.push(value);
                }
            } else {
                // Split and duplicate records retain extension fields from their source.
                let source_index = source_id.as_ref()
                    .and_then(|id| snapshot.events.iter().position(|old| &old.id == id));
                let value = if let Some(index) = source_index {
                    let mut value = raw[index].clone();
                    update_calendar_record(&mut value, &snapshot.events[index], event)?;
                    value
                } else {
                    serde_json::to_value(event)?
                };
                output.push(value);
            }
        }
        let bytes = serde_json::to_vec_pretty(&output)?;
        let still_current = || self.matches_disk_locked(snapshot) && valid();
        if snapshot.source.is_none() {
            Self::create_checked(&self.events_path, &bytes, still_current)?;
        } else {
            crate::common::atomic_file::save_atomic_if(&self.events_path, &bytes, still_current)?;
        }
        drop(transaction);
        self.refresh_admitted();
        Ok(result)
    }

    fn create_checked(
        path: &std::path::Path,
        bytes: &[u8],
        still_current: impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        // Stage on the profile volume before creating the optional Calendar
        // directory; publication must never replace a concurrent creator.
        let directory = path.parent().expect("calendar file has parent");
        let root = directory.parent().expect("calendar directory has parent");
        let mut staged = tempfile::NamedTempFile::new_in(root)?;
        staged.write_all(bytes)?;
        staged.flush()?;
        staged.as_file().sync_all()?;
        anyhow::ensure!(still_current(), "Calendar request is no longer current");
        std::fs::create_dir_all(directory)?;
        anyhow::ensure!(still_current(), "Calendar request is no longer current");
        staged
            .persist_noclobber(path)
            .map_err(|error| error.error)?;
        Ok(())
    }

    pub fn shutdown(&self) {
        self.active.store(false, Ordering::Release);
        let _operation = self
            .operation_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        drop(
            self.watcher
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take(),
        );
        drop(
            self.callback_gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
    }
}

fn update_calendar_record(
    raw: &mut serde_json::Value, old: &CalendarEvent, new: &CalendarEvent,
) -> anyhow::Result<()> {
    let before = serde_json::to_value(old)?;
    let after = serde_json::to_value(new)?;
    let target = raw.as_object_mut().ok_or_else(|| anyhow::anyhow!("Expected a Calendar event object"))?;
    for (key, value) in after.as_object().expect("Calendar event serializes as an object") {
        if before.get(key) != Some(value) {
            if let Some(existing) = target.get_mut(key) {
                merge_calendar_fields(existing, value.clone());
            } else {
                target.insert(key.clone(), value.clone());
            }
        }
    }
    Ok(())
}

// Replace known serialized fields while retaining extensions at object boundaries.
fn merge_calendar_fields(target: &mut serde_json::Value, fields: serde_json::Value) {
    match (target, fields) {
        (serde_json::Value::Object(target), serde_json::Value::Object(fields)) => {
            // Externally tagged recurrence end variants must replace one another.
            let variants = ["Never", "OnDate", "AfterCount"];
            if fields.keys().any(|key| variants.contains(&key.as_str())) {
                target.retain(|key, _| !variants.contains(&key.as_str()) || fields.contains_key(key));
            }
            for (key, value) in fields {
                if let Some(existing) = target.get_mut(&key) {
                    merge_calendar_fields(existing, value);
                } else {
                    target.insert(key, value);
                }
            }
        }
        (target, value) => *target = value,
    }
}

#[cfg(test)]
mod tests {
    use super::{CheckedCalendarOwner, LoadState, NaiveDate, load_events_typed, relevant_event};
    use crate::platform::app_data::AppDataRoot;
    use std::sync::Arc;

    #[test]
    fn ordinary_mutations_preserve_extensions_and_reject_stale_or_corrupt_files() {
        use super::{CalendarMutation, RecurrenceScope, expand_instances};
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let path = temp.path().join("calendar/events.json");
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        let original = br#"[{"id":"a","title":"One","start":"2026-09-06T09:30:00","created_at":"2026-09-06T09:30:00","extension":{"value":42}},{"id":"b","title":"Two","start":"2026-09-07T09:30:00","created_at":"2026-09-07T09:30:00","extra":[1,2]}]"#;
        std::fs::write(&path, original).unwrap();
        let owner = CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        drop(owner.watcher.lock().unwrap().take());
        let snapshot = owner.snapshot();
        let now = snapshot.events[0].start;
        let instance = |snapshot: &Arc<super::CheckedCalendarSnapshot>| {
            expand_instances(&snapshot.events[0..1], now, now + chrono::Duration::seconds(1), 64).remove(0)
        };
        let mut edited = snapshot.events[0].clone();
        edited.title = "Edited".into();
        let edit = CalendarMutation::Edit { occurrence: instance(&snapshot), scope: RecurrenceScope::All, event: edited };
        assert!(owner.mutate_if_current(&snapshot, edit.clone(), now, || false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        owner.mutate_if_current(&snapshot, edit.clone(), now, || true).unwrap();
        assert!(owner.mutate_if_current(&snapshot, edit, now, || true).is_err());
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved[0]["title"], "Edited");
        assert_eq!(saved[0]["extension"]["value"], 42);
        assert_eq!(saved[1]["extra"], serde_json::json!([1,2]));
        let current = owner.snapshot();
        owner.mutate_if_current(&current, CalendarMutation::Duplicate { occurrence: instance(&current) }, now, || true).unwrap();
        let current = owner.snapshot();
        assert_eq!(current.events.len(), 3);
        owner.mutate_if_current(&current, CalendarMutation::Delete { occurrence: instance(&current), scope: RecurrenceScope::All }, now, || true).unwrap();
        let current = owner.snapshot();
        assert_eq!(current.events.len(), 2);
        let mut created = current.events[0].clone();
        created.id = "created".into();
        let create = CalendarMutation::Create(created);
        std::fs::write(&path, b"broken").unwrap();
        assert!(owner.mutate_if_current(&current, create.clone(), now, || true).is_err());
        owner.refresh().unwrap();
        assert!(owner.mutate_if_current(&owner.snapshot(), create, now, || true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"broken");
        owner.shutdown();
    }

    #[test]
    fn snooze_checked_preserves_duration_and_extensions_and_rejects_replay() {
        use super::{CalendarMutation, expand_instances};
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let path = temp.path().join("calendar/events.json");
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        let original = br#"[{"id":"a","title":"One","start":"2026-09-06T09:30:00","duration_minutes":30,"created_at":"2026-09-06T09:30:00","extension":{"value":42}}]"#;
        std::fs::write(&path, original).unwrap();
        let owner = CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        drop(owner.watcher.lock().unwrap().take());
        let snapshot = owner.snapshot();
        let now = snapshot.events[0].start;
        let occurrence = expand_instances(&snapshot.events, now, now + chrono::Duration::seconds(1), 1)
            .remove(0);
        let mutation = CalendarMutation::Snooze { occurrence, minutes: 1440 };
        assert!(owner.mutate_if_current(&snapshot, mutation.clone(), now, || false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        owner.mutate_if_current(&snapshot, mutation.clone(), now, || true).unwrap();
        assert!(owner.mutate_if_current(&snapshot, mutation, now, || true).is_err());
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved[0]["start"], "2026-09-07T09:30:00");
        assert_eq!(saved[0]["duration_minutes"], 30);
        assert!(saved[0].get("end").is_none());
        assert_eq!(saved[0]["extension"]["value"], 42);
        assert_eq!(owner.snapshot().events[0].start, now + chrono::Duration::days(1));
        owner.shutdown();
    }

    #[test]
    fn ordinary_create_rechecks_authority_at_publication() {
        use super::CalendarMutation;
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let owner = CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        drop(owner.watcher.lock().unwrap().take());
        let now = NaiveDate::from_ymd_opt(2026, 9, 6).unwrap().and_hms_opt(9, 30, 0).unwrap();
        let request = super::parse_calendar_add("2026-09-08 all-day New event", now).unwrap();
        let event = super::event_from_request(request, now);
        let snapshot = owner.snapshot();
        let calls = std::cell::Cell::new(0);
        assert!(owner.mutate_if_current(&snapshot, CalendarMutation::Create(event.clone()), now, || {
            calls.set(calls.get() + 1);
            calls.get() == 1
        }).is_err());
        assert!(!owner.events_path.exists());
        owner.mutate_if_current(&snapshot, CalendarMutation::Create(event), now, || true).unwrap();
        assert_eq!(owner.snapshot().events.len(), 1);
        owner.shutdown();
    }

    #[test]
    fn pathless_rescan_is_admitted() {
        let event =
            notify::Event::new(notify::EventKind::Other).set_flag(notify::event::Flag::Rescan);
        assert!(relevant_event(
            &event,
            std::path::Path::new("calendar/events.json"),
            std::path::Path::new("calendar")
        ));
        assert!(!relevant_event(
            &notify::Event::new(notify::EventKind::Other),
            std::path::Path::new("calendar/events.json"),
            std::path::Path::new("calendar")
        ));
    }

    #[test]
    fn shutdown_drains_manual_refresh_waiting_on_transaction_without_publication() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let owner = CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        drop(owner.watcher.lock().unwrap().take());
        let before = owner.snapshot();
        std::fs::create_dir(temp.path().join("calendar")).unwrap();
        std::fs::write(temp.path().join("calendar/events.json"), b"[]").unwrap();
        let transaction = super::calendar_event_transaction_guard();
        let refreshing = {
            let owner = owner.clone();
            std::thread::spawn(move || owner.refresh())
        };
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while owner.callback_gate.try_lock().is_ok() {
            assert!(
                std::time::Instant::now() < deadline,
                "refresh did not acquire gate"
            );
            std::thread::yield_now();
        }
        let stopping = {
            let owner = owner.clone();
            std::thread::spawn(move || owner.shutdown())
        };
        while owner.active.load(std::sync::atomic::Ordering::Acquire) {
            assert!(
                std::time::Instant::now() < deadline,
                "shutdown did not fence owner"
            );
            std::thread::yield_now();
        }
        drop(transaction);
        refreshing.join().unwrap().unwrap();
        stopping.join().unwrap();
        assert!(Arc::ptr_eq(&before, &owner.snapshot()));
    }

    #[test]
    fn dashboard_calendar_open_rejects_changed_disk_before_watcher_publication() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let path = temp.path().join("calendar/events.json");
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        std::fs::write(&path, br#"[{"id":"a","title":"One","start":"2026-09-06T09:30:00","created_at":"2026-09-06T09:30:00"}]"#).unwrap();
        let owner = CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        drop(owner.watcher.lock().unwrap().take());
        let painted = owner.snapshot();
        assert_eq!(painted.events.len(), 1);
        assert!(owner.snapshot_is_current(&painted));
        std::fs::write(&path, b"[]").unwrap();
        assert!(Arc::ptr_eq(&painted, &owner.snapshot()));
        assert!(!owner.snapshot_is_current(&painted));
        assert!(!owner.state_path.exists());
        owner.shutdown();
    }

    #[test]
    fn dashboard_calendar_dispatch_rechecks_disk_after_successful_worker_preflight() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let path = temp.path().join("calendar/events.json");
        std::fs::create_dir(path.parent().unwrap()).unwrap();
        let original = br#"[{"id":"a","title":"One","start":"2026-09-06T09:30:00","created_at":"2026-09-06T09:30:00"}]"#;
        std::fs::write(&path, original).unwrap();
        let owner = CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        drop(owner.watcher.lock().unwrap().take());
        let painted = owner.snapshot();
        let worker = owner.clone();
        let receipt = painted.clone();
        let admitted = std::thread::spawn(move || worker.snapshot_is_current(&receipt)).join().unwrap();
        assert!(admitted);
        // The worker finished but its completion has not yet mounted the view.
        std::fs::write(&path, b"[]").unwrap();
        assert!(Arc::ptr_eq(&painted, &owner.snapshot()));
        let mut mounted = false;
        assert!(!owner.dispatch_if_current(&painted, || mounted = true));
        assert!(!mounted);
        assert!(!owner.state_path.exists());
        std::fs::write(&path, original).unwrap();
        assert!(owner.dispatch_if_current(&painted, || mounted = true));
        assert!(mounted);
        owner.shutdown();
    }

    #[test]
    fn dashboard_calendar_state_replacement_excludes_interleaved_event_writer() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let owner = CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        drop(owner.watcher.lock().unwrap().take());
        let now = NaiveDate::from_ymd_opt(2026, 9, 6).unwrap().and_hms_opt(9, 30, 0).unwrap();
        let snapshot = owner.snapshot();
        owner.write_state_if_current(&snapshot, now.date(), now, || true).unwrap();
        let next = now.date().succ_opt().unwrap();
        let calls = std::cell::Cell::new(0);
        let writer = std::cell::RefCell::new(None);
        owner.write_state_if_current(&snapshot, next, now, || {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                // At the final pre-rename check, let a competing event writer
                // try the shared transaction, then wait for normal admission.
                let (send, receive) = std::sync::mpsc::channel();
                let state_path = owner.state_path.clone();
                let events_path = owner.events_path.clone();
                writer.replace(Some(std::thread::spawn(move || {
                    let excluded = matches!(
                        super::CALENDAR_EVENT_TRANSACTION.try_lock(),
                        Err(std::sync::TryLockError::WouldBlock)
                    );
                    send.send(excluded).unwrap();
                    let _events = super::calendar_event_transaction_guard();
                    let state: super::CalendarState =
                        serde_json::from_slice(&std::fs::read(state_path).unwrap()).unwrap();
                    std::fs::write(events_path, b"[]").unwrap();
                    state.last_viewed_day
                })));
                assert!(receive.recv_timeout(std::time::Duration::from_secs(5)).unwrap());
            }
            true
        }).unwrap();
        assert_eq!(writer.into_inner().unwrap().join().unwrap(), Some(next));
        assert!(!owner.snapshot_is_current(&snapshot));
        owner.shutdown();
    }

    #[test]
    fn first_state_write_does_not_clobber_a_late_creator() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let owner = CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        let snapshot = owner.snapshot();
        let now = NaiveDate::from_ymd_opt(2026, 9, 6)
            .unwrap()
            .and_hms_opt(9, 30, 0)
            .unwrap();
        let calls = std::cell::Cell::new(0);
        let path = temp.path().join("calendar/state.json");
        let result = owner.write_state_if_current(&snapshot, now.date(), now, || {
            let next = calls.get() + 1;
            calls.set(next);
            if next == 3 {
                std::fs::write(&path, b"independent").unwrap();
            }
            true
        });
        assert!(result.is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"independent");
        owner.shutdown();
    }

    #[test]
    fn watcher_observes_calendar_directory_created_after_start() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let (send, receive) = std::sync::mpsc::channel();
        let owner = CheckedCalendarOwner::start(
            &root,
            Arc::new(move || {
                let _ = send.send(());
            }),
        )
        .unwrap();
        while receive.try_recv().is_ok() {}
        std::fs::create_dir(temp.path().join("calendar")).unwrap();
        std::fs::write(temp.path().join("calendar/events.json"), br#"[{"id":"a","title":"One","start":"2026-09-06T09:30:00","created_at":"2026-09-06T09:30:00"}]"#).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while owner.snapshot().events.is_empty() {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!remaining.is_zero(), "calendar watcher did not publish");
            receive
                .recv_timeout(remaining)
                .expect("calendar watcher wake");
        }
        assert!(owner.snapshot().actionable);
        owner.shutdown();
    }

    #[test]
    fn missing_directory_is_not_created_and_invalid_store_retains_last_good() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let owner = CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        assert!(!temp.path().join("calendar").exists());
        assert!(owner.snapshot().actionable);
        std::fs::create_dir(temp.path().join("calendar")).unwrap();
        let events = temp.path().join("calendar/events.json");
        std::fs::write(&events, br#"[{"id":"a","title":"One","start":"2026-09-06T09:30:00","created_at":"2026-09-06T09:30:00"}]"#).unwrap();
        owner.refresh().unwrap();
        let good = owner.snapshot();
        assert_eq!(good.events.len(), 1);
        std::fs::write(&events, b"broken").unwrap();
        owner.refresh().unwrap();
        let invalid = owner.snapshot();
        assert_eq!(invalid.events.as_ref(), good.events.as_ref());
        assert!(!invalid.actionable);
        assert!(invalid.status.is_some());
        std::fs::remove_file(&events).unwrap();
        owner.refresh().unwrap();
        assert!(!owner.snapshot().actionable);
        owner.shutdown();
    }

    #[test]
    fn dashboard_calendar_add_checks_authority_preserves_extensions_and_publishes() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let owner = CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        let path = temp.path().join("calendar/events.json");
        let now = NaiveDate::from_ymd_opt(2026, 9, 6).unwrap().and_hms_opt(9, 30, 0).unwrap();
        let request = || super::parse_calendar_add("2026-09-08 all-day New event", now).unwrap();
        let empty = owner.snapshot();
        let calls = std::cell::Cell::new(0);
        assert!(owner.add_if_current(&empty, request(), now, || {
            calls.set(calls.get() + 1);
            calls.get() == 1
        }).is_err());
        assert!(!path.exists());
        owner.add_if_current(&empty, request(), now, || true).unwrap();
        let added = owner.snapshot();
        assert_eq!(added.events.len(), 1);
        let event = &added.events[0];
        assert_eq!(event.title, "New event");
        assert!(event.all_day && event.reminders.is_empty());
        assert_eq!(event.start.to_string(), "2026-09-08 00:00:00");
        let dashboard = super::build_snapshot_from_events(&added.events, now);
        assert!(dashboard.events_today.is_empty());
        assert_eq!(dashboard.events_next_7_days.len(), 1);
        assert_eq!(dashboard.events_next_7_days[0].source_event_id, event.id);
        assert_eq!(dashboard.month_markers, [event.start.date()]);
        assert_eq!(dashboard.event_titles[&event.id], event.title);
        assert!(owner.add_if_current(&empty, request(), now, || true).is_err());
        let original = br#"[{"id":"a","title":"One","start":"2026-09-06T09:30:00","created_at":"2026-09-06T09:30:00","extension":[42]}] "#;
        std::fs::write(&path, original).unwrap();
        assert!(owner.add_if_current(&added, request(), now, || true).is_err());
        assert_eq!(std::fs::read(&path).unwrap().as_slice(), original);
        owner.refresh().unwrap();
        owner.add_if_current(&owner.snapshot(), request(), now, || true).unwrap();
        let saved: serde_json::Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved[0]["extension"][0], 42);
        assert_eq!(owner.snapshot().events.len(), 2);
        std::fs::write(&path, b"malformed").unwrap();
        owner.refresh().unwrap();
        assert!(owner.add_if_current(&owner.snapshot(), request(), now, || true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"malformed");
        owner.shutdown();
    }

    #[test]
    fn state_write_requires_current_snapshot_and_exact_disk_source() {
        let temp = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(temp.path().join("settings.json")).unwrap();
        let owner = CheckedCalendarOwner::start(&root, Arc::new(|| {})).unwrap();
        let snapshot = owner.snapshot();
        let now = NaiveDate::from_ymd_opt(2026, 9, 6)
            .unwrap()
            .and_hms_opt(9, 30, 0)
            .unwrap();
        assert!(
            owner
                .write_state_if_current(&snapshot, now.date(), now, || false)
                .is_err()
        );
        assert!(!temp.path().join("calendar").exists());
        let calls = std::cell::Cell::new(0);
        assert!(
            owner
                .write_state_if_current(&snapshot, now.date(), now, || {
                    let next = calls.get() + 1;
                    calls.set(next);
                    next == 1
                })
                .is_err()
        );
        assert!(!temp.path().join("calendar").exists());
        owner
            .write_state_if_current(&snapshot, now.date(), now, || true)
            .unwrap();
        let state_path = temp.path().join("calendar/state.json");
        let saved = std::fs::read(&state_path).unwrap();
        std::fs::write(temp.path().join("calendar/events.json"), b"[]").unwrap();
        assert!(
            owner
                .write_state_if_current(&snapshot, now.date(), now, || true)
                .is_err()
        );
        assert_eq!(std::fs::read(&state_path).unwrap(), saved);
        assert!(matches!(
            load_events_typed(temp.path().join("calendar/events.json")).unwrap(),
            LoadState::Loaded(_)
        ));
        owner.shutdown();
    }
}
