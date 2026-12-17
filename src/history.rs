use crate::actions::Action;
use crate::common::persistence::{
    LoadState, PersistenceError, load_json, save_json_atomic, save_json_atomic_replaceable,
};
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, RwLock};

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub query: String,
    #[serde(skip)]
    pub query_lc: String,
    pub action: Action,
    #[serde(default)]
    pub source: Option<String>,
    #[serde(default)]
    pub timestamp: i64,
}

pub const HISTORY_FILE: &str = "history.json";
pub const HISTORY_PINS_FILE: &str = "history_pins.json";
static PINS_TRANSACTION: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));
static HISTORY_TRANSACTION: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct HistoryPin {
    pub action_id: String,
    pub label: String,
    pub desc: String,
    pub args: Option<String>,
    pub query: String,
    #[serde(default)]
    pub timestamp: i64,
}

impl HistoryPin {
    pub fn from_history(entry: &HistoryEntry) -> Self {
        Self {
            action_id: entry.action.action.clone(),
            label: entry.action.label.clone(),
            desc: entry.action.desc.clone(),
            args: entry.action.args.clone(),
            query: entry.query.clone(),
            timestamp: entry.timestamp,
        }
    }

    pub fn matches_action(&self, action: &Action) -> bool {
        self.matches_id(&action.action, action.args.as_deref())
    }

    pub fn matches_id(&self, action_id: &str, args: Option<&str>) -> bool {
        self.action_id == action_id && self.args.as_deref() == args
    }

    pub fn update_from_action(&mut self, action: &Action) -> bool {
        let mut changed = false;
        if self.label != action.label {
            self.label = action.label.clone();
            changed = true;
        }
        if self.desc != action.desc {
            self.desc = action.desc.clone();
            changed = true;
        }
        if self.args != action.args {
            self.args = action.args.clone();
            changed = true;
        }
        changed
    }
}

impl PartialEq for HistoryPin {
    fn eq(&self, other: &Self) -> bool {
        self.action_id == other.action_id && self.args == other.args
    }
}

impl Eq for HistoryPin {}

static HISTORY: Lazy<RwLock<VecDeque<HistoryEntry>>> = Lazy::new(|| {
    let hist = load_history_internal().unwrap_or_else(|e| {
        tracing::error!("failed to load history: {e}");
        VecDeque::new()
    });
    RwLock::new(hist)
});

#[cfg(test)]
std::thread_local! {
    static WITH_HISTORY_TEST_ACQUISITIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn reset_with_history_test_acquisition_count() {
    WITH_HISTORY_TEST_ACQUISITIONS.with(|count| count.set(0));
}

#[cfg(test)]
pub(crate) fn with_history_test_acquisition_count() -> usize {
    WITH_HISTORY_TEST_ACQUISITIONS.with(std::cell::Cell::get)
}

pub fn poison_history_lock() {
    let _ = std::panic::catch_unwind(|| {
        if let Ok(_guard) = HISTORY.write() {
            panic!("poison");
        }
    });
}

fn load_history_internal() -> anyhow::Result<VecDeque<HistoryEntry>> {
    load_history_from_path(HISTORY_FILE)
}

fn load_history_from_path(path: impl AsRef<Path>) -> anyhow::Result<VecDeque<HistoryEntry>> {
    let mut list: Vec<HistoryEntry> = match load_json(path)? {
        LoadState::Missing | LoadState::Empty => Vec::new(),
        LoadState::Loaded(list) => list,
    };
    for e in &mut list {
        e.query_lc = e.query.to_lowercase();
    }
    Ok(list.into())
}

/// Read through the stock parser and compare the entire durable sequence and exact row.
/// Call again at an effect boundary; this read alone does not reserve the source.
pub fn checked_history_snapshot_matches(
    path: impl AsRef<Path>,
    expected: &VecDeque<HistoryEntry>,
    index: usize,
    entry: &HistoryEntry,
    current: impl Fn() -> bool,
) -> anyhow::Result<bool> {
    let path = path.as_ref();
    let _permit = crate::common::repair_watch::require_path_read(path)?;
    let _transaction = history_transaction_guard();
    if !current() {
        return Ok(false);
    }
    let durable = load_history_from_path(path)?;
    if durable != *expected || durable.get(index) != Some(entry) || !current() {
        return Ok(false);
    }
    let final_read = load_history_from_path(path)?;
    Ok(final_read == *expected && final_read.get(index) == Some(entry))
}

/// Capture the entire canonical History sequence for a checked clear.
pub fn checked_clear_snapshot(path: impl AsRef<Path>, current: impl Fn() -> bool) -> anyhow::Result<VecDeque<HistoryEntry>> {
    let path = path.as_ref();
    let _permit = crate::common::repair_watch::require_path_read(path)?;
    let _transaction = history_transaction_guard();
    anyhow::ensure!(current(), "History clear was superseded");
    let snapshot = load_history_from_path(path)?;
    anyhow::ensure!(current(), "History clear was superseded");
    Ok(snapshot)
}

/// Atomically replace exactly the reviewed history with the stock success audit entry.
/// The effect claim runs immediately before replacement and is retained across atomic retries.
pub fn checked_clear_with_audit(expected: &VecDeque<HistoryEntry>, audit: HistoryEntry, limit: usize,
    current: impl Fn() -> bool, claim: impl Fn() -> bool) -> anyhow::Result<()> {
    checked_clear_at(Path::new(HISTORY_FILE), expected, audit, limit, current, claim, true)
}

fn checked_clear_at(path: &Path, expected: &VecDeque<HistoryEntry>,
    mut audit: HistoryEntry, limit: usize, current: impl Fn() -> bool, claim: impl Fn() -> bool, publish: bool) -> anyhow::Result<()> {
    let _permit = crate::common::repair_watch::require_path_read(path)?;
    let _transaction = history_transaction_guard();
    anyhow::ensure!(current() && load_history_from_path(path)? == *expected, "History changed or clear was superseded");
    audit.query_lc = audit.query.to_lowercase();
    if audit.timestamp == 0 { audit.timestamp = chrono::Utc::now().timestamp(); }
    let mut replacement = VecDeque::new();
    if limit != 0 { replacement.push_front(audit); }
    let bytes = serde_json::to_vec_pretty(&replacement)?;
    let claimed = std::cell::Cell::new(false);
    crate::common::atomic_file::save_atomic_if(path, &bytes, || {
        if !current() || !load_history_from_path(path).is_ok_and(|actual| actual == *expected) { return false; }
        if !claimed.get() {
            if !claim() { return false; }
            claimed.set(true);
        }
        current() && load_history_from_path(path).is_ok_and(|actual| actual == *expected) && current()
    })?;
    if publish {
        if let Ok(mut history) = HISTORY.write() { *history = replacement; }
    }
    Ok(())
}

/// Load a persisted history fixture through the same parser used by startup.
/// This remains test-only so measurement helpers do not widen the runtime API.
#[cfg(test)]
pub(crate) fn load_startup_profile_history(
    path: impl AsRef<Path>,
) -> anyhow::Result<VecDeque<HistoryEntry>> {
    load_history_from_path(path)
}

/// Save the current HISTORY list to `history.json`.
pub fn save_history() -> anyhow::Result<()> {
    let _transaction = history_transaction_guard();
    let replacement = get_history();
    update_history_at(HISTORY_FILE, |_| Ok(replacement)).map(|_| ())
}

/// Append an entry to the history and persist the list. The `limit` parameter
/// specifies the maximum number of entries kept.
pub fn append_history(mut entry: HistoryEntry, limit: usize) -> anyhow::Result<()> {
    entry.query_lc = entry.query.to_lowercase();
    if entry.timestamp == 0 {
        entry.timestamp = chrono::Utc::now().timestamp();
    }
    let _transaction = history_transaction_guard();
    let committed = update_history_at(HISTORY_FILE, move |mut history| {
        history.push_front(entry);
        while history.len() > limit {
            history.pop_back();
        }
        Ok(history)
    })?;
    if let Ok(mut history) = HISTORY.write() {
        *history = committed;
    }
    Ok(())
}

/// Run a closure while holding a lock on the history list.
///
/// The closure receives a reference to the current list which should only be
/// used within the scope of the closure. This avoids cloning the entire
/// history for read-only operations.
pub fn with_history<R>(f: impl FnOnce(&VecDeque<HistoryEntry>) -> R) -> Option<R> {
    let h = HISTORY.read().ok()?;
    #[cfg(test)]
    WITH_HISTORY_TEST_ACQUISITIONS.with(|count| count.set(count.get().saturating_add(1)));
    Some(f(&h))
}

/// Return a clone of the current history list.
pub fn get_history() -> VecDeque<HistoryEntry> {
    with_history(|h| h.iter().cloned().collect()).unwrap_or_default()
}

/// Replace only the in-memory history snapshot for an isolated workload test.
/// This avoids quadratic persistence through repeated per-entry appends.
#[cfg(test)]
pub(crate) fn replace_history_for_test(entries: VecDeque<HistoryEntry>) -> HistoryReplacementGuard {
    let original = {
        let mut history = HISTORY
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::replace(&mut *history, entries)
    };
    HistoryReplacementGuard(Some(original))
}

#[cfg(test)]
pub(crate) struct HistoryReplacementGuard(Option<VecDeque<HistoryEntry>>);

#[cfg(test)]
impl Drop for HistoryReplacementGuard {
    fn drop(&mut self) {
        if let Some(original) = self.0.take() {
            let mut history = HISTORY
                .write()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            *history = original;
        }
    }
}

/// Clear all history entries and persist the empty list to `history.json`.
pub fn clear_history() -> anyhow::Result<()> {
    let _transaction = history_transaction_guard();
    let committed = update_history_at(HISTORY_FILE, |mut history| {
        history.clear();
        Ok(history)
    })?;
    if let Ok(mut history) = HISTORY.write() {
        *history = committed;
    }
    Ok(())
}

fn update_history_at(
    path: impl AsRef<Path>,
    mutate: impl FnOnce(VecDeque<HistoryEntry>) -> anyhow::Result<VecDeque<HistoryEntry>>,
) -> anyhow::Result<VecDeque<HistoryEntry>> {
    let path = path.as_ref();
    let current = load_history_from_path(path)?;
    let next = mutate(current)?;
    let list: Vec<_> = next.iter().cloned().collect();
    save_json_atomic_replaceable(path, &list)?;
    Ok(next)
}

fn history_transaction_guard() -> MutexGuard<'static, ()> {
    HISTORY_TRANSACTION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn load_pins(path: &str) -> anyhow::Result<Vec<HistoryPin>> {
    match load_pins_typed(path)? {
        LoadState::Missing | LoadState::Empty => Ok(Vec::new()),
        LoadState::Loaded(pins) => Ok(pins),
    }
}

pub fn load_pins_typed(
    path: impl AsRef<Path>,
) -> Result<LoadState<Vec<HistoryPin>>, PersistenceError> {
    let path = path.as_ref();
    let _permit = crate::common::repair_watch::require_persisted_read(path)?;
    load_pins_typed_unfenced(path)
}

fn load_pins_typed_unfenced(
    path: impl AsRef<Path>,
) -> Result<LoadState<Vec<HistoryPin>>, PersistenceError> {
    load_json(path)
}

pub fn save_pins(path: &str, pins: &[HistoryPin]) -> anyhow::Result<()> {
    replace_pins(path, pins.to_vec()).map(|_| ())
}

pub fn replace_pins(path: &str, replacement: Vec<HistoryPin>) -> anyhow::Result<Vec<HistoryPin>> {
    update_pins(path, move |pins| {
        *pins = replacement;
        Ok(true)
    })
}

pub fn update_pins(
    path: &str,
    mutate: impl FnOnce(&mut Vec<HistoryPin>) -> anyhow::Result<bool>,
) -> anyhow::Result<Vec<HistoryPin>> {
    update_pins_with_save(path, mutate, |path, pins| {
        save_json_atomic(path, pins).map_err(Into::into)
    })
}

/// Pin exactly the reviewed durable history row. Both path permits precede
/// either transaction lock. The pins owner takes its usual lock first, then
/// History (a leaf: append/clear/save never acquire the pins lock). Neither
/// callback may re-enter a store. Keep both locks through atomic replacement.
pub fn checked_pin_history_entry(
    pins_path: &str,
    history_path: &Path,
    expected: &VecDeque<HistoryEntry>,
    index: usize,
    pins_current: impl Fn(&[HistoryPin]) -> bool,
    current: impl Fn() -> bool,
) -> anyhow::Result<Vec<HistoryPin>> {
    let entry = expected
        .get(index)
        .ok_or_else(|| anyhow::anyhow!("History row unavailable"))?;
    let _permit = crate::common::repair_watch::require_path_read(history_path)?;
    update_pins_with_save(
        pins_path,
        |pins| {
            anyhow::ensure!(
                pins_current(pins) && !pins.iter().any(|pin| pin.matches_action(&entry.action)),
                "History pins changed; choose the row again"
            );
            pins.push(HistoryPin::from_history(entry));
            Ok(true)
        },
        |path, pins| {
            let _history = history_transaction_guard();
            anyhow::ensure!(
                current() && load_history_from_path(history_path)? == *expected,
                "History changed; choose the row again"
            );
            let bytes = serde_json::to_vec_pretty(pins)?;
            // Non-owner edits can still occur while staging or retrying a replace.
            crate::common::atomic_file::save_atomic_if(Path::new(path), &bytes, || {
                current()
                    && load_pins_typed_unfenced(path).is_ok_and(|state| match state {
                        LoadState::Missing | LoadState::Empty => pins_current(&[]),
                        LoadState::Loaded(rows) => pins_current(&rows),
                    })
                    && load_history_from_path(history_path).is_ok_and(|rows| rows == *expected)
            })
        },
    )
}

fn update_pins_with_save(
    path: &str,
    mutate: impl FnOnce(&mut Vec<HistoryPin>) -> anyhow::Result<bool>,
    save: impl FnOnce(&str, &[HistoryPin]) -> anyhow::Result<()>,
) -> anyhow::Result<Vec<HistoryPin>> {
    let _permit = crate::common::repair_watch::require_path_read(Path::new(path))?;
    let _transaction = pins_transaction_guard();
    let mut pins = match load_pins_typed_unfenced(path)? {
        LoadState::Missing | LoadState::Empty => Vec::new(),
        LoadState::Loaded(pins) => pins,
    };
    if mutate(&mut pins)? {
        save(path, &pins)?;
    }
    Ok(pins)
}

pub(crate) fn pins_transaction_guard() -> MutexGuard<'static, ()> {
    PINS_TRANSACTION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn toggle_pin(path: &str, pin: &HistoryPin) -> anyhow::Result<bool> {
    let pin = pin.clone();
    let mut now_pinned = false;
    update_pins(path, |pins| {
        if let Some(index) = pins.iter().position(|existing| existing == &pin) {
            pins.remove(index);
        } else {
            pins.push(pin);
            now_pinned = true;
        }
        Ok(true)
    })?;
    Ok(now_pinned)
}

pub fn upsert_pin(path: &str, pin: &HistoryPin) -> anyhow::Result<bool> {
    let pin = pin.clone();
    let mut added = false;
    update_pins(path, |pins| {
        if let Some(existing) = pins
            .iter_mut()
            .find(|existing| existing.matches_id(&pin.action_id, pin.args.as_deref()))
        {
            *existing = pin;
        } else {
            pins.push(pin);
            added = true;
        }
        Ok(true)
    })?;
    Ok(added)
}

pub fn remove_pin(path: &str, action_id: &str, args: Option<&str>) -> anyhow::Result<bool> {
    let action_id = action_id.to_owned();
    let args = args.map(str::to_owned);
    let mut removed = false;
    update_pins(path, |pins| {
        let Some(index) = pins
            .iter()
            .position(|pin| pin.matches_id(&action_id, args.as_deref()))
        else {
            return Ok(false);
        };
        pins.remove(index);
        removed = true;
        Ok(true)
    })?;
    Ok(removed)
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct PinRecomputeReport {
    pub updated: usize,
    pub missing: usize,
}

pub fn recompute_pins<F>(path: &str, mut resolve: F) -> anyhow::Result<PinRecomputeReport>
where
    F: FnMut(&HistoryPin) -> Option<Action>,
{
    let mut report = PinRecomputeReport::default();
    update_pins(path, |pins| {
        let mut changed = false;
        for pin in pins {
            if let Some(action) = resolve(pin) {
                if pin.update_from_action(&action) {
                    report.updated += 1;
                    changed = true;
                }
            } else {
                report.missing += 1;
            }
        }
        Ok(changed)
    })?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::actions::Action;
    use std::sync::{Arc, Barrier};
    use tempfile::tempdir;

    static TEST_MUTEX: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

    #[test]
    fn checked_clear_atomically_commits_audit_and_refuses_drift() {
        let dir = tempdir().unwrap(); let path = dir.path().join("history.json");
        let audit = HistoryEntry { query: "HI clear".into(), query_lc: String::new(), action: crate::plugins::history::clear_action("hi clear").unwrap(), source: Some("Enter".into()), timestamp: 0 };
        std::fs::write(&path, serde_json::to_vec(&[audit.clone()]).unwrap()).unwrap();
        let expected = checked_clear_snapshot(&path, || true).unwrap();
        let mut newer = audit.clone(); newer.query = "newer".into();
        std::fs::write(&path, serde_json::to_vec(&[newer.clone(), audit.clone()]).unwrap()).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(checked_clear_at(&path, &expected, audit.clone(), 10, || true, || true, false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        std::fs::write(&path, serde_json::to_vec(&[audit.clone()]).unwrap()).unwrap();
        let expected = checked_clear_snapshot(&path, || true).unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(checked_clear_at(&path, &expected, audit.clone(), 10, || true, || false, false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
        let mut injected = newer.clone(); injected.query = "racing prepend".into();
        let injected_bytes = serde_json::to_vec(&[injected, audit.clone()]).unwrap();
        assert!(checked_clear_at(&path, &expected, audit.clone(), 10, || true, || {
            std::fs::write(&path, &injected_bytes).unwrap(); true
        }, false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), injected_bytes);
        std::fs::write(&path, &before).unwrap();
        checked_clear_at(&path, &expected, audit.clone(), 10, || true, || true, false).unwrap();
        let result = load_history_from_path(&path).unwrap();
        assert_eq!(result.len(), 1); assert_eq!(result[0].query, audit.query);
        assert_eq!(result[0].query_lc, "hi clear"); assert_ne!(result[0].timestamp, 0);
        assert_eq!(result[0].action, audit.action); assert_eq!(result[0].source, audit.source);
        checked_clear_at(&path, &result, audit, 0, || true, || true, false).unwrap();
        assert!(load_history_from_path(&path).unwrap().is_empty());
        std::fs::write(&path, b"[broken").unwrap();
        let before = std::fs::read(&path).unwrap();
        assert!(checked_clear_snapshot(&path, || true).is_err());
        assert!(checked_clear_at(&path, &VecDeque::new(), newer, 10, || true, || true, false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn checked_pin_history_entry_refuses_racing_history_before_replace() {
        let dir = tempdir().unwrap();
        let history = dir.path().join(HISTORY_FILE);
        let pins = dir.path().join(HISTORY_PINS_FILE);
        let row = HistoryEntry {
            query: "Exact query".into(),
            query_lc: "exact query".into(),
            action: Action {
                label: "Generated".into(),
                desc: "Fixture".into(),
                action: "query:fixture".into(),
                args: Some(String::new()),
            },
            source: None,
            timestamp: 42,
        };
        let expected = VecDeque::from([row.clone()]);
        std::fs::write(&history, serde_json::to_vec(&expected).unwrap()).unwrap();
        std::fs::write(&pins, b"[]").unwrap();
        let mut newer = row;
        newer.query = "Replacement".into();
        let replacement = serde_json::to_vec(&[newer]).unwrap();
        let checked = std::cell::Cell::new(false);
        let result = checked_pin_history_entry(
            pins.to_str().unwrap(), &history, &expected, 0, |rows| rows.is_empty(),
            || {
                assert!(matches!(PINS_TRANSACTION.try_lock(), Err(std::sync::TryLockError::WouldBlock)));
                assert!(matches!(HISTORY_TRANSACTION.try_lock(), Err(std::sync::TryLockError::WouldBlock)));
                if checked.replace(true) {
                    std::fs::write(&history, &replacement).unwrap();
                }
                true
            },
        );
        assert!(result.is_err());
        assert_eq!(std::fs::read(history).unwrap(), replacement);
        assert_eq!(std::fs::read(pins).unwrap(), b"[]");
    }

    #[test]
    fn checked_history_snapshot_rejects_prepend_and_last_authority_change() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("history.json");
        let row = HistoryEntry {
            query: "App One".into(),
            query_lc: "app one".into(),
            action: Action { label: "One".into(), desc: "App".into(), action: "one.exe".into(), args: Some("--flag".into()) },
            source: None,
            timestamp: 7,
        };
        std::fs::write(&path, serde_json::to_vec(&[row.clone()]).unwrap()).unwrap();
        let snapshot = load_history_from_path(&path).unwrap();
        assert!(checked_history_snapshot_matches(&path, &snapshot, 0, &row, || true).unwrap());
        assert!(!checked_history_snapshot_matches(&path, &snapshot, 1, &row, || true).unwrap());
        let mut earlier = row.clone();
        earlier.query = "Newer".into();
        std::fs::write(&path, serde_json::to_vec(&[earlier, row.clone()]).unwrap()).unwrap();
        assert!(!checked_history_snapshot_matches(&path, &snapshot, 0, &row, || true).unwrap());
        std::fs::write(&path, serde_json::to_vec(&[row.clone()]).unwrap()).unwrap();
        let calls = std::cell::Cell::new(0);
        assert!(!checked_history_snapshot_matches(&path, &snapshot, 0, &row, || {
            calls.set(calls.get() + 1);
            if calls.get() == 2 {
                std::fs::write(&path, b"[]").unwrap();
            }
            true
        }).unwrap());
    }

    fn pin(action_id: &str) -> HistoryPin {
        HistoryPin {
            action_id: action_id.into(),
            label: action_id.into(),
            desc: "Test".into(),
            args: None,
            query: action_id.into(),
            timestamp: 1,
        }
    }

    #[test]
    fn pin_roundtrip_and_toggle() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("pins.json");
        let pin = HistoryPin {
            action_id: "action:one".into(),
            label: "One".into(),
            desc: "Test".into(),
            args: Some("--flag".into()),
            query: "one".into(),
            timestamp: 123,
        };

        save_pins(path.to_str().unwrap(), std::slice::from_ref(&pin)).expect("save pins");
        let loaded = load_pins(path.to_str().unwrap()).expect("load pins");
        assert_eq!(loaded, vec![pin.clone()]);

        let now_pinned = toggle_pin(path.to_str().unwrap(), &pin).expect("toggle off");
        assert!(!now_pinned);
        let cleared = load_pins(path.to_str().unwrap()).expect("load after clear");
        assert!(cleared.is_empty());

        let now_pinned = toggle_pin(path.to_str().unwrap(), &pin).expect("toggle on");
        assert!(now_pinned);
        let reloaded = load_pins(path.to_str().unwrap()).expect("load after add");
        assert_eq!(reloaded, vec![pin]);
    }

    #[test]
    fn pin_identity_uses_action_id_and_args() {
        let pin = HistoryPin {
            action_id: "action:one".into(),
            label: "One".into(),
            desc: "Test".into(),
            args: Some("--flag".into()),
            query: "one".into(),
            timestamp: 1,
        };
        let same_action = HistoryPin {
            action_id: "action:one".into(),
            label: "One Updated".into(),
            desc: "Other".into(),
            args: Some("--flag".into()),
            query: "two".into(),
            timestamp: 2,
        };
        let different_args = HistoryPin {
            action_id: "action:one".into(),
            label: "One".into(),
            desc: "Test".into(),
            args: Some("--other".into()),
            query: "one".into(),
            timestamp: 1,
        };
        assert_eq!(pin, same_action);
        assert_ne!(pin, different_args);
    }

    #[test]
    fn upsert_and_recompute_pins() {
        let dir = tempdir().expect("tempdir");
        let path = dir.path().join("pins.json");
        let pin = HistoryPin {
            action_id: "action:one".into(),
            label: "One".into(),
            desc: "Old".into(),
            args: None,
            query: "one".into(),
            timestamp: 10,
        };
        let added = upsert_pin(path.to_str().unwrap(), &pin).expect("upsert add");
        assert!(added);

        let updated_pin = HistoryPin {
            action_id: "action:one".into(),
            label: "One Updated".into(),
            desc: "New".into(),
            args: None,
            query: "two".into(),
            timestamp: 11,
        };
        let added = upsert_pin(path.to_str().unwrap(), &updated_pin).expect("upsert update");
        assert!(!added);

        let report = recompute_pins(path.to_str().unwrap(), |pin| {
            if pin.action_id == "action:one" {
                Some(Action {
                    label: "One Fresh".into(),
                    desc: "Fresh".into(),
                    action: pin.action_id.clone(),
                    args: None,
                })
            } else {
                None
            }
        })
        .expect("recompute");
        assert_eq!(report.updated, 1);
        assert_eq!(report.missing, 0);

        let pins = load_pins(path.to_str().unwrap()).expect("reload pins");
        assert_eq!(pins.len(), 1);
        assert_eq!(pins[0].label, "One Fresh");
        assert_eq!(pins[0].desc, "Fresh");

        let removed = remove_pin(path.to_str().unwrap(), "action:one", None).expect("remove pin");
        assert!(removed);
        let pins = load_pins(path.to_str().unwrap()).expect("reload pins");
        assert!(pins.is_empty());
    }

    #[test]
    fn pin_typed_states_defaults_and_pretty_schema_are_compatible() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempdir().unwrap();
        let missing = dir.path().join("missing.json");
        assert_eq!(load_pins_typed(&missing).unwrap(), LoadState::Missing);
        let empty = dir.path().join("empty.json");
        std::fs::write(&empty, " \r\n").unwrap();
        assert_eq!(load_pins_typed(&empty).unwrap(), LoadState::Empty);
        assert!(toggle_pin(empty.to_str().unwrap(), &pin("initialized")).unwrap());
        assert_eq!(load_pins(empty.to_str().unwrap()).unwrap().len(), 1);
        let legacy = dir.path().join("legacy.json");
        std::fs::write(
            &legacy,
            r#"[{"action_id":"old","label":"Old","desc":"","args":null,"query":"old"}]"#,
        )
        .unwrap();
        let loaded = load_pins(legacy.to_str().unwrap()).unwrap();
        assert_eq!(loaded[0].timestamp, 0);
        let saved = dir.path().join("nested").join("pins.json");
        save_pins(saved.to_str().unwrap(), &loaded).unwrap();
        assert_eq!(
            std::fs::read_to_string(saved).unwrap(),
            serde_json::to_string_pretty(&loaded).unwrap()
        );
        let malformed = dir.path().join("malformed.json");
        std::fs::write(&malformed, "{").unwrap();
        assert!(matches!(
            load_pins_typed(&malformed).unwrap_err(),
            PersistenceError::MalformedJson { .. }
        ));
        assert!(matches!(
            load_pins_typed(dir.path()).unwrap_err(),
            PersistenceError::Read { .. }
        ));
    }

    #[test]
    fn malformed_pins_reject_every_mutation_family_unchanged() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempdir().unwrap();
        let path = dir.path().join("pins.json");
        let invalid = b"not pins";
        std::fs::write(&path, invalid).unwrap();
        let path = path.to_str().unwrap();
        assert!(toggle_pin(path, &pin("toggle")).is_err());
        assert!(upsert_pin(path, &pin("upsert")).is_err());
        assert!(remove_pin(path, "remove", None).is_err());
        assert!(recompute_pins(path, |_| None).is_err());
        assert!(save_pins(path, &[pin("replace")]).is_err());
        assert_eq!(std::fs::read(path).unwrap(), invalid);
        let unreadable = dir.path().to_str().unwrap();
        assert!(toggle_pin(unreadable, &pin("toggle")).is_err());
        assert!(upsert_pin(unreadable, &pin("upsert")).is_err());
        assert!(remove_pin(unreadable, "remove", None).is_err());
        assert!(recompute_pins(unreadable, |_| None).is_err());
        assert!(save_pins(unreadable, &[pin("replace")]).is_err());
    }

    #[test]
    fn concurrent_pin_upserts_both_survive() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempdir().unwrap();
        let path = Arc::new(dir.path().join("pins.json").to_string_lossy().into_owned());
        let barrier = Arc::new(Barrier::new(3));
        let handles = ["first", "second"].map(|action_id| {
            let path = Arc::clone(&path);
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                upsert_pin(&path, &pin(action_id)).unwrap();
            })
        });
        barrier.wait();
        for handle in handles {
            handle.join().unwrap();
        }
        let pins = load_pins(&path).unwrap();
        assert!(pins.contains(&pin("first")));
        assert!(pins.contains(&pin("second")));
    }

    #[test]
    fn failed_pin_save_retains_destination() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempdir().unwrap();
        let path = dir.path().join("pins.json");
        let original = vec![pin("saved")];
        std::fs::write(&path, serde_json::to_vec_pretty(&original).unwrap()).unwrap();
        let result = update_pins_with_save(
            path.to_str().unwrap(),
            |pins| {
                pins.push(pin("lost"));
                Ok(true)
            },
            |_path, _pins| anyhow::bail!("deterministic save failure"),
        );
        assert!(result.is_err());
        assert_eq!(load_pins(path.to_str().unwrap()).unwrap(), original);
    }

    #[test]
    fn missing_history_initializes_but_malformed_update_is_rejected_unchanged() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempdir().unwrap();
        let path = dir.path().join("history.json");
        let entry = HistoryEntry {
            query: "test".into(),
            query_lc: "test".into(),
            action: Action {
                label: "Test".into(),
                desc: String::new(),
                action: "test:run".into(),
                args: None,
            },
            source: None,
            timestamp: 1,
        };
        update_history_at(&path, |mut history| {
            history.push_front(entry.clone());
            Ok(history)
        })
        .unwrap();
        assert_eq!(load_history_from_path(&path).unwrap().len(), 1);

        let invalid = b"not query history";
        std::fs::write(&path, invalid).unwrap();
        assert!(update_history_at(&path, |_| Ok(VecDeque::new())).is_err());
        assert_eq!(std::fs::read(path).unwrap(), invalid);
    }
}
