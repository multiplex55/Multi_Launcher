//! GPUI's session-scoped admission to the shared timer and Inbox owners.
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::notifications::InboxService;
use crate::platform::app_data::AppDataRoot;
use crate::plugins::timer::{self, ACTIVE_TIMERS};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimerKind {
    Countdown,
    Alarm,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompletionRead {
    /// A bounded, newest-first view of the pending queue.
    Recent(usize),
    /// Consume the pending batch in completion order.
    Drain,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimerRow {
    pub id: u64,
    pub generation: u64,
    pub label: String,
    pub remaining: Duration,
    pub start_ts: u64,
    pub kind: TimerKind,
    pub paused: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DashboardTimerAction {
    Pause(u64),
    Cancel(u64),
}

impl DashboardTimerAction {
    pub fn id(self) -> u64 {
        match self {
            Self::Pause(id) | Self::Cancel(id) => id,
        }
    }

    pub fn query(self) -> &'static str {
        match self {
            Self::Pause(_) => "timer pause",
            Self::Cancel(_) => "timer cancel",
        }
    }

    pub fn command(self) -> crate::commands::TimerCommand {
        match self {
            Self::Pause(id) => crate::commands::TimerCommand::Pause(id),
            Self::Cancel(id) => crate::commands::TimerCommand::Cancel(id),
        }
    }

    pub fn action(self) -> crate::actions::Action {
        let (verb, wire) = match self {
            Self::Pause(_) => ("Pause", "pause"),
            Self::Cancel(_) => ("Cancel", "cancel"),
        };
        let id = self.id();
        crate::actions::Action {
            label: format!("{verb} timer {id}"),
            desc: "Timer".into(),
            action: format!("timer:{wire}:{id}"),
            args: None,
        }
    }
}

pub struct TimerSession {
    session: [u8; 16],
    alarm_path: String,
    owned: Mutex<Option<HashSet<u64>>>,
    inbox: Mutex<Option<InboxService>>,
    restore_started: AtomicBool,
}

impl TimerSession {
    pub fn start(root: AppDataRoot, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Self, String> {
        let alarm_path = root
            .path()
            .join(timer::ALARMS_FILE)
            .to_str()
            .ok_or("Alarm path is not valid Unicode")?
            .to_owned();
        let session = rand::random::<u128>().max(1).to_le_bytes();
        if !timer::reserve_gpui_timer(session) {
            return Err("Timer notifications already have an owner".into());
        }
        let mut inbox = match InboxService::start(root, wake.clone()) {
            Ok(inbox) => inbox,
            Err(error) => {
                timer::release_gpui_timer(session);
                return Err(error.to_string());
            }
        };
        if !timer::attach_gpui_timer_inbox(inbox.publisher(), session, wake, alarm_path.clone()) {
            let _ = inbox.shutdown_checked();
            timer::release_gpui_timer(session);
            return Err("Timer notifications already have an owner".into());
        }
        Ok(Self {
            session,
            alarm_path,
            owned: Mutex::new(Some(HashSet::new())),
            inbox: Mutex::new(Some(inbox)),
            restore_started: AtomicBool::new(false),
        })
    }

    pub fn restore_alarms(&self) -> Result<(), String> {
        if self.restore_started.swap(true, Ordering::AcqRel) {
            return Err("Alarms were already restored".into());
        }
        let mut owned = self.owned.lock().map_err(|_| "Timer session unavailable")?;
        let owned = owned.as_mut().ok_or("Timer session closed")?;
        owned.extend(
            timer::restore_session_alarms(&self.alarm_path).map_err(|error| error.to_string())?,
        );
        Ok(())
    }

    pub fn start_alarm(&self, input: &str, label: &str, sound: &str) -> Result<u64, String> {
        let mut owned = self.owned.lock().map_err(|_| "Timer session unavailable")?;
        let owned = owned.as_mut().ok_or("Timer session closed")?;
        let spec = timer::parse_alarm_spec(input).map_err(|error| error.to_string())?;
        if !crate::sound::SOUND_NAMES.contains(&sound) {
            return Err("Choose a valid sound".into());
        }
        let name = (!label.is_empty()).then(|| label.to_owned());
        let id = timer::start_session_alarm(&self.alarm_path, spec, name, sound.to_owned())
            .map_err(|error| error.to_string())?;
        owned.insert(id);
        Ok(id)
    }

    pub fn start_timer(&self, duration: &str, label: &str, sound: &str) -> Result<u64, String> {
        let mut owned = self.owned.lock().map_err(|_| "Timer session unavailable")?;
        let owned = owned.as_mut().ok_or("Timer session closed")?;
        let duration =
            timer::parse_duration(duration).ok_or("Enter a positive, valid duration.")?;
        if !crate::sound::SOUND_NAMES.contains(&sound) {
            return Err("Choose a valid sound".into());
        }
        let label = if label.is_empty() {
            None
        } else {
            Some(label.to_owned())
        };
        let id = timer::try_start_timer_named(duration, label, sound.to_owned())
            .map_err(|error| error.to_string())?;
        owned.insert(id);
        Ok(id)
    }

    /// Start a typed countdown only after the caller's final effect claim.
    pub fn start_typed_timer_if(
        &self,
        duration: &str,
        label: &str,
        current: impl Fn() -> bool,
        claim: impl Fn() -> bool,
    ) -> Result<u64, String> {
        let mut owned = self.owned.lock().map_err(|_| "Timer session unavailable")?;
        let owned = owned.as_mut().ok_or("Timer session closed")?;
        let duration = timer::parse_duration(duration)
            .ok_or("invalid or non-positive timer duration")?;
        let name = (!label.is_empty()).then(|| label.to_owned());
        let id = timer::start_session_timer_if(duration, name, "None".into(), current, claim)
            .map_err(|error| error.to_string())?;
        owned.insert(id);
        Ok(id)
    }

    /// Persist a typed alarm before publishing its exact session occurrence.
    /// `current` must remain a liveness check after `claim` succeeds, because
    /// a transient atomic rename failure can retry without claiming twice.
    pub fn start_typed_alarm_if(
        &self,
        input: &str,
        label: &str,
        current: impl Fn() -> bool,
        claim: impl Fn() -> bool,
    ) -> Result<u64, String> {
        let mut owned = self.owned.lock().map_err(|_| "Timer session unavailable")?;
        let owned = owned.as_mut().ok_or("Timer session closed")?;
        let spec = timer::parse_alarm_spec(input).map_err(|error| error.to_string())?;
        let name = (!label.is_empty()).then(|| label.to_owned());
        let id = timer::start_session_alarm_if(
            &self.alarm_path, spec, name, "None".into(), current, claim,
        ).map_err(|error| error.to_string())?;
        owned.insert(id);
        Ok(id)
    }

    pub fn rows(&self) -> Vec<TimerRow> {
        self.try_rows().unwrap_or_default()
    }

    /// None means the snapshot is temporarily unavailable, not that timers ended.
    pub fn try_rows(&self) -> Option<Vec<TimerRow>> {
        let owned = self.owned.try_lock().ok()?;
        let Some(owned) = owned.as_ref() else {
            return Some(Vec::new());
        };
        let active = ACTIVE_TIMERS.try_lock().ok()?;
        let now = Instant::now();
        let mut rows: Vec<_> = owned
            .iter()
            .filter_map(|id| active.get(id))
            .map(|entry| TimerRow {
                id: entry.id,
                generation: entry.generation,
                label: entry.label.clone(),
                start_ts: entry.start_ts,
                kind: if entry.persist { TimerKind::Alarm } else { TimerKind::Countdown },
                paused: entry.paused,
                remaining: if entry.paused {
                    entry.remaining
                } else {
                    entry.deadline.saturating_duration_since(now)
                },
            })
            .collect();
        rows.sort_by_key(|row| row.id);
        Some(rows)
    }

    pub fn cancel(&self, id: u64, generation: u64) -> Result<bool, String> {
        self.cancel_if(id, generation, || true, || true)
    }

    pub fn cancel_if(
        &self,
        id: u64,
        generation: u64,
        current: impl Fn() -> bool,
        claim: impl Fn() -> bool,
    ) -> Result<bool, String> {
        let Ok(mut owned) = self.owned.lock() else {
            return Err("Timer session unavailable".into());
        };
        let Some(owned) = owned.as_mut() else {
            return Err("Timer session closed".into());
        };
        if !owned.contains(&id) {
            return Ok(false);
        }
        if !timer::cancel_session_entry_if(&self.alarm_path, id, generation, current, claim)
            .map_err(|error| error.to_string())?
        {
            return Ok(false);
        }
        owned.remove(&id);
        Ok(true)
    }

    /// Toggle an exact countdown receipt from the Timer form.
    pub fn set_countdown_paused_if(&self, id: u64, generation: u64, expected_paused: bool, current: impl Fn() -> bool) -> Result<bool, String> {
        self.set_timer_paused_if(id, generation, TimerKind::Countdown, expected_paused, current, || true)
    }

    /// Toggle the captured live occurrence without changing the alarm file.
    pub fn set_timer_paused_if(
        &self,
        id: u64,
        generation: u64,
        kind: TimerKind,
        expected_paused: bool,
        current: impl Fn() -> bool,
        claim: impl Fn() -> bool,
    ) -> Result<bool, String> {
        let owned = self.owned.lock().map_err(|_| "Timer session unavailable")?;
        let owned = owned.as_ref().ok_or("Timer session closed")?;
        if !owned.contains(&id) { return Ok(false); }
        timer::set_session_timer_paused_if(
            std::path::Path::new(&self.alarm_path), id, generation, kind == TimerKind::Alarm,
            expected_paused, current, claim,
        ).map_err(|error| error.to_string())
    }

    /// None means the exact session queue is temporarily locked. The UI uses
    /// this nonblocking boundary to check capability at the point of consumption.
    pub fn try_completion_messages(&self, read: CompletionRead) -> Option<Vec<String>> {
        timer::try_gpui_timer_messages(self.session, read)
    }

    /// Keep blocking session maintenance on the timer wake worker.
    pub fn settle_wake(&self) -> Option<String> {
        if let Ok(mut owned) = self.owned.lock()
            && let Some(owned) = owned.as_mut()
            && let Ok(active) = ACTIVE_TIMERS.lock()
        {
            owned.retain(|id| active.contains_key(id));
        }
        timer::take_gpui_alarm_error(self.session)
    }

    /// Retire the exact timer/Inbox session; call off the UI thread.
    pub fn shutdown(&self) -> Result<(), String> {
        let mut owned = self.owned.lock().map_err(|_| "Timer session unavailable")?;
        if let Some(ids) = owned.take() {
            timer::detach_gpui_timer_inbox(self.session, &ids.into_iter().collect::<Vec<_>>());
        }
        let result = if let Some(mut inbox) = self
            .inbox
            .lock()
            .map_err(|_| "Timer Inbox unavailable")?
            .take()
        {
            inbox.shutdown_checked()
        } else {
            Ok(())
        };
        timer::release_gpui_timer(self.session);
        result
    }
}

impl Drop for TimerSession {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::{CompletionRead, TimerSession};
    use crate::platform::app_data::AppDataRoot;
    use crate::plugins::timer;
    use std::sync::Arc;

    #[test]
    fn typed_creation_checks_effect_before_publish_and_preserves_alarm_bytes() {
        let _owner = crate::plugins::timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let session = TimerSession::start(root, Arc::new(|| {})).unwrap();
        session.restore_alarms().unwrap();
        let claims = std::cell::Cell::new(0);
        assert!(session.start_typed_timer_if("1h", "tea", || false, || { claims.set(claims.get() + 1); true }).is_err());
        assert_eq!(claims.get(), 0);
        assert!(session.start_typed_timer_if("1h", "tea", || true, || false).is_err());
        assert!(session.rows().is_empty());
        assert!(session.start_typed_alarm_if("1d 12:00", "alarm", || true, || false).is_err());
        assert!(session.rows().is_empty());
        let alarm_path = dir.path().join("alarms.json");
        assert!(!alarm_path.exists());

        let timer_id = session.start_typed_timer_if("1h", "tea", || true, || true).unwrap();
        assert_eq!(timer::ACTIVE_TIMERS.lock().unwrap().get(&timer_id).unwrap().sound, "None");
        let alarm_claims = std::cell::Cell::new(0);
        let alarm_id = session.start_typed_alarm_if("1d 12:00", "alarm", || true, || {
            alarm_claims.set(alarm_claims.get() + 1);
            true
        }).unwrap();
        assert_eq!(alarm_claims.get(), 1);
        assert_eq!(timer::ACTIVE_TIMERS.lock().unwrap().get(&alarm_id).unwrap().sound, "None");
        let changed = b"[]";
        std::fs::write(&alarm_path, changed).unwrap();
        let before = session.rows();
        assert!(session.start_typed_alarm_if("1d 13:00", "other", || true, || { claims.set(claims.get() + 1); true }).is_err());
        assert_eq!(claims.get(), 0);
        assert_eq!(session.rows().iter().map(|row| row.id).collect::<Vec<_>>(), before.iter().map(|row| row.id).collect::<Vec<_>>());
        assert_eq!(std::fs::read(&alarm_path).unwrap(), changed);
        session.shutdown().unwrap();
    }

    #[test]
    fn session_start_cancel_is_generation_checked_and_retired() {
        let _owner = crate::plugins::timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let session = TimerSession::start(root, Arc::new(|| {})).unwrap();
        let second = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        assert!(TimerSession::start(second, Arc::new(|| {})).is_err());
        assert!(session.start_timer("invalid", "label", "None").is_err());
        assert!(session.rows().is_empty());
        let id = session.start_timer("1h", "exact label", "None").unwrap();
        let row = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert_eq!(row.label, "exact label");
        assert!(!session.cancel(id, row.generation.wrapping_add(1)).unwrap());
        assert!(session.cancel(id, row.generation).unwrap());
        assert!(!session.cancel(id, row.generation).unwrap());
        let still_active = session.start_timer("1h", "retire", "None").unwrap();
        session.shutdown().unwrap();
        assert!(
            !crate::plugins::timer::ACTIVE_TIMERS
                .lock()
                .unwrap()
                .contains_key(&still_active)
        );
        assert!(session.start_timer("1h", "", "None").is_err());
        let next_root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let next = TimerSession::start(next_root.clone(), Arc::new(|| {})).unwrap();
        drop(session);
        assert!(TimerSession::start(next_root, Arc::new(|| {})).is_err());
        drop(next);
        let final_root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let last = TimerSession::start(final_root, Arc::new(|| {})).unwrap();
        last.shutdown().unwrap();
    }

    #[test]
    fn dashboard_timer_cancel_checks_occurrence_and_effect_before_mutation() {
        let _owner = timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let session = TimerSession::start(root, Arc::new(|| {})).unwrap();
        let id = session.start_timer("1h", "owned", "None").unwrap();
        let row = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert_eq!(Some(row.start_ts), timer::timer_start_ts(id));
        assert!(!session.cancel_if(id, row.generation + 1, || true, || panic!("stale row claimed")).unwrap());
        assert!(session.cancel_if(id, row.generation, || false, || panic!("revoked row claimed")).is_err());
        assert!(session.cancel_if(id, row.generation, || true, || false).is_err());
        assert_eq!(session.rows().into_iter().find(|current| current.id == id).unwrap().generation, row.generation);
        assert!(session.cancel_if(id, row.generation, || true, || true).unwrap());
        assert!(!session.cancel_if(id, row.generation, || true, || panic!("missing row claimed")).unwrap());
        session.shutdown().unwrap();
    }

    #[test]
    fn countdown_pause_resume_rejects_stale_receipts_and_preserves_alarm_bytes() {
        use super::TimerKind;
        let _owner = crate::plugins::timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let session = TimerSession::start(root, Arc::new(|| {})).unwrap();
        session.restore_alarms().unwrap();
        let alarm = session.start_alarm("1d 12:00", "alarm", "None").unwrap();
        let alarm_bytes = std::fs::read(dir.path().join("alarms.json")).unwrap();
        let id = session.start_timer("1h", "timer", "None").unwrap();
        let original = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert_eq!(original.kind, TimerKind::Countdown);
        assert!(!original.paused);
        assert!(!session.set_countdown_paused_if(id, original.generation + 1, false, || true).unwrap());
        assert!(session.set_countdown_paused_if(id, original.generation, false, || false).is_err());
        assert!(session.set_countdown_paused_if(id, original.generation, false, || true).unwrap());
        assert_eq!(timer::session_heap_generation_for_test(id), None);
        let paused = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert!(paused.paused);
        assert_eq!(paused.generation, original.generation.wrapping_add(1));
        assert_eq!(session.rows().into_iter().find(|row| row.id == id).unwrap().remaining, paused.remaining);
        crate::plugins::timer::fire_session_timer_for_test(id, original.generation);
        assert!(session.try_completion_messages(CompletionRead::Drain).unwrap().is_empty());
        assert!(!session.set_countdown_paused_if(id, original.generation, false, || true).unwrap());
        assert!(session.set_countdown_paused_if(id, paused.generation, true, || true).unwrap());
        assert_eq!(timer::session_heap_generation_for_test(id), Some(paused.generation.wrapping_add(1)));
        let resumed = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert!(!resumed.paused);
        assert_eq!(resumed.generation, paused.generation.wrapping_add(1));
        crate::plugins::timer::fire_session_timer_for_test(id, paused.generation);
        assert!(session.try_completion_messages(CompletionRead::Drain).unwrap().is_empty());
        let alarm_row = session.rows().into_iter().find(|row| row.id == alarm).unwrap();
        assert_eq!(alarm_row.kind, TimerKind::Alarm);
        assert!(session.set_countdown_paused_if(alarm, alarm_row.generation, false, || true).is_err());
        assert_eq!(std::fs::read(dir.path().join("alarms.json")).unwrap(), alarm_bytes);
        session.shutdown().unwrap();
        assert!(session.set_countdown_paused_if(id, resumed.generation, false, || true).is_err());
    }

    #[test]
    fn dashboard_alarm_pause_keeps_wall_preimage_and_rejects_due_or_stale_occurrences() {
        use super::TimerKind;
        let _owner = timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let path = dir.path().join("alarms.json");
        let session = TimerSession::start(root.clone(), Arc::new(|| {})).unwrap();
        session.restore_alarms().unwrap();
        let id = session.start_alarm("1d 12:00", "pause target", "None").unwrap();
        let before = session.rows().into_iter().find(|row| row.id == id).unwrap();
        let original = std::fs::read(&path).unwrap();
        let mut external = original.clone();
        external.push(b' ');
        let no_claim = || -> bool { panic!("stale alarm attempted to claim pause") };
        assert!(!session.set_timer_paused_if(id, before.generation + 1, TimerKind::Alarm, false, || true, no_claim).unwrap());
        assert!(session.set_timer_paused_if(id, before.generation, TimerKind::Countdown, false, || true, no_claim).is_err());
        std::fs::write(&path, &external).unwrap();
        assert!(session.set_timer_paused_if(id, before.generation, TimerKind::Alarm, false, || true, no_claim).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), external);
        std::fs::write(&path, &original).unwrap();
        assert!(session.set_timer_paused_if(id, before.generation, TimerKind::Alarm, false, || true, || {
            std::fs::write(&path, &external).unwrap();
            true
        }).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), external);
        let unchanged = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert_eq!(unchanged.generation, before.generation);
        assert!(!unchanged.paused);

        std::fs::write(&path, &original).unwrap();
        assert!(session.set_timer_paused_if(id, before.generation, TimerKind::Alarm, false, || true, || true).unwrap());
        let paused = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert!(paused.paused);
        assert_eq!(paused.generation, before.generation + 1);
        assert_eq!(paused.start_ts, before.start_ts);
        assert_eq!(timer::session_heap_generation_for_test(id), None);
        timer::fire_session_timer_for_test(id, before.generation);
        timer::fire_session_timer_for_test(id, paused.generation);
        let still_paused = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert_eq!(still_paused, paused);
        assert!(session.try_completion_messages(CompletionRead::Drain).unwrap().is_empty());
        assert_eq!(std::fs::read(&path).unwrap(), original);

        assert!(session.set_timer_paused_if(id, paused.generation, TimerKind::Alarm, true, || true, || true).unwrap());
        let resumed = session.rows().into_iter().find(|row| row.id == id).unwrap();
        assert!(!resumed.paused);
        assert_eq!(resumed.start_ts, paused.start_ts);
        assert_eq!(timer::session_heap_generation_for_test(id), Some(resumed.generation));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        assert!(session.set_timer_paused_if(id, resumed.generation, TimerKind::Alarm, false, || true, || true).unwrap());
        session.shutdown().unwrap();

        let next = TimerSession::start(root, Arc::new(|| {})).unwrap();
        next.restore_alarms().unwrap();
        let restored = next.rows().into_iter().find(|row| row.label == "pause target").unwrap();
        assert!(!restored.paused);
        assert_eq!(restored.start_ts, before.start_ts);
        assert_eq!(std::fs::read(&path).unwrap(), original);
        timer::fire_session_timer_for_test(restored.id, restored.generation);
        assert!(!next.set_timer_paused_if(restored.id, restored.generation, TimerKind::Alarm, false, || true, no_claim).unwrap());
        timer::fire_session_timer_for_test(restored.id, restored.generation);
        assert_eq!(next.try_completion_messages(CompletionRead::Drain).unwrap(), ["Alarm triggered: pause target"]);
        next.shutdown().unwrap();
    }

    #[test]
    fn alarm_persists_restores_and_failed_cancel_keeps_exact_bytes_and_entry() {
        let _owner = crate::plugins::timer::TEST_TIMER_INBOX_LOCK.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let first = TimerSession::start(root.clone(), Arc::new(|| {})).unwrap();
        std::fs::write(dir.path().join("alarms.json"), b" \r\n").unwrap();
        first.restore_alarms().unwrap();
        let id = first.start_alarm("1d 12:00", "saved", "None").unwrap();
        first.start_alarm("1d 13:00", "untouched", "None").unwrap();
        let path = dir.path().join("alarms.json");
        let saved = std::fs::read(&path).unwrap();
        first.shutdown().unwrap();
        assert!(
            !crate::plugins::timer::ACTIVE_TIMERS
                .lock()
                .unwrap()
                .contains_key(&id)
        );
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        let second = TimerSession::start(root.clone(), Arc::new(|| {})).unwrap();
        second.restore_alarms().unwrap();
        assert!(second.restore_alarms().is_err());
        let row = second
            .rows()
            .into_iter()
            .find(|row| row.label == "saved")
            .unwrap();
        let still_live = || second.rows().into_iter().any(|current| {
            current.id == row.id && current.generation == row.generation
        });
        assert!(!second.cancel_if(row.id, row.generation.wrapping_add(1), || true, || {
            panic!("stale alarm receipt attempted to claim the write")
        }).unwrap());
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        assert!(still_live());

        for replacement in [b"[]".as_slice(), b"{broken".as_slice()] {
            std::fs::write(&path, replacement).unwrap();
            assert!(second.cancel_if(row.id, row.generation, || true, || {
                panic!("changed alarm file attempted to claim the write")
            }).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), replacement);
            assert!(still_live());
        }
        std::fs::write(&path, &saved).unwrap();
        assert!(second.cancel_if(row.id, row.generation, || false, || {
            panic!("revoked alarm receipt attempted to claim the write")
        }).is_err());
        assert!(second.cancel_if(row.id, row.generation, || true, || false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), saved);
        assert!(still_live());

        let claims = std::cell::Cell::new(0);
        assert!(second.cancel_if(row.id, row.generation, || true, || {
            claims.set(claims.get() + 1);
            true
        }).unwrap());
        assert_eq!(claims.get(), 1);
        assert!(!still_live());
        let committed = std::fs::read(&path).unwrap();
        second.shutdown().unwrap();

        let third = TimerSession::start(root, Arc::new(|| {})).unwrap();
        third.restore_alarms().unwrap();
        let restored = third.rows();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].label, "untouched");
        assert_eq!(std::fs::read(&path).unwrap(), committed);
        third.shutdown().unwrap();
    }
}
