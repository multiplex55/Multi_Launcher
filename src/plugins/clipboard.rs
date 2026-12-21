use crate::actions::Action;
use crate::common::json_watch::{JsonWatcher, watch_json};
use crate::common::persistence::{
    LoadState, PersistenceError, load_json, save_json_atomic_replaceable,
};
use crate::gui::theme::widgets::labeled_form_row;
use crate::platform::protected_clipboard::{ClipboardError, ClipboardRead, read_clipboard_briefly};
use crate::plugin::Plugin;
use eframe::egui;
use once_cell::sync::Lazy;
use serde_json;
use std::collections::VecDeque;
use std::path::Path;
use std::sync::{
    Arc, Mutex, MutexGuard,
    atomic::{AtomicU64, Ordering},
};

pub const CLIPBOARD_FILE: &str = "clipboard_history.json";

/// Project stored history without reading the system clipboard or updating it.
pub fn project_history_list(query: &str, history: &VecDeque<String>) -> Vec<Action> {
    let Some(rest) = crate::common::strip_prefix_ci(query.trim(), "cb") else { return Vec::new(); };
    let filter = rest.trim().to_lowercase();
    let filter = if filter == "list" { "" } else { filter.as_str() };
    history.iter().enumerate()
        .filter(|(_, entry)| entry.to_lowercase().contains(filter))
        .map(|(index, entry)| Action {
            label: entry.clone(), desc: "Clipboard".into(),
            action: format!("clipboard:copy:{index}"), args: None,
        }).collect()
}

static CLIPBOARD_VERSION: AtomicU64 = AtomicU64::new(0);
static CLIPBOARD_TRANSACTION: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

/// Load clipboard history from `path`.
///
/// Returns an empty queue when the file is missing or empty.
pub fn load_history(path: &str) -> anyhow::Result<VecDeque<String>> {
    Ok(match load_history_typed(path)? {
        LoadState::Missing | LoadState::Empty => VecDeque::new(),
        LoadState::Loaded(list) => list.into(),
    })
}

pub fn load_history_typed(
    path: impl AsRef<Path>,
) -> Result<LoadState<Vec<String>>, PersistenceError> {
    load_json(path)
}

/// Save the clipboard `history` to `path`.
pub fn save_history(path: &str, history: &VecDeque<String>) -> anyhow::Result<()> {
    let replacement = history.clone();
    update_history_file(path, move |current| {
        *current = replacement;
        Ok(true)
    })
    .map(|_| ())
}

/// Result of a clipboard history update that was compared with the caller's
/// full captured snapshot while holding the same transaction lock as writes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckedHistoryUpdate {
    Updated,
    Conflict,
}

/// Replace history only if it still equals the full snapshot the caller read.
pub fn save_history_if_unchanged(
    path: &str,
    expected: &VecDeque<String>,
    replacement: &VecDeque<String>,
) -> anyhow::Result<CheckedHistoryUpdate> {
    let mut outcome = CheckedHistoryUpdate::Conflict;
    let replacement = replacement.clone();
    update_history_file(path, |current| {
        if current != expected {
            return Ok(false);
        }
        *current = replacement;
        outcome = CheckedHistoryUpdate::Updated;
        Ok(true)
    })?;
    Ok(outcome)
}

/// Result of a guarded effect, distinguishing changed/unreadable disk from revoked authority.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GuardedHistoryOutcome { Updated, Conflict, Unreadable, Stale, Failed }
/// Compare the complete ordered history and guard every atomic replacement attempt.
pub fn replace_history_guarded(path: impl AsRef<Path>, expected: &[String], replacement: &[String], current: &dyn Fn() -> bool) -> GuardedHistoryOutcome {
    let _transaction = clipboard_transaction_guard();
    if !current() { return GuardedHistoryOutcome::Stale; }
    let rows = match load_history_typed(path.as_ref()) { Ok(LoadState::Missing | LoadState::Empty) => Vec::new(), Ok(LoadState::Loaded(rows)) => rows, Err(_) => return GuardedHistoryOutcome::Unreadable };
    if rows != expected { return GuardedHistoryOutcome::Conflict; }
    if !current() { return GuardedHistoryOutcome::Stale; }
    let Ok(bytes) = serde_json::to_vec_pretty(replacement) else { return GuardedHistoryOutcome::Failed; };
    match crate::common::atomic_file::save_atomic_replaceable_if(path.as_ref(), &bytes, current) {
        Ok(()) => { bump_clipboard_version(); GuardedHistoryOutcome::Updated },
        Err(_) if !current() => GuardedHistoryOutcome::Stale,
        Err(_) => GuardedHistoryOutcome::Failed,
    }
}

/// Copy only the exact reviewed occurrence while serializing with history writers.
/// Clipboard reads in the stock watcher finish before it acquires this transaction,
/// so there is no clipboard-to-transaction lock nesting in that path.
pub fn copy_history_if_unchanged(
    path: impl AsRef<Path>, expected: &[String], index: usize,
    backend: &dyn crate::clipboard_modify::clipboard::ClipboardBackend,
    current: &dyn Fn() -> bool,
) -> GuardedHistoryOutcome {
    let _transaction = clipboard_transaction_guard();
    if !current() { return GuardedHistoryOutcome::Stale; }
    let rows = match load_history_typed(path) {
        Ok(LoadState::Missing | LoadState::Empty) => Vec::new(),
        Ok(LoadState::Loaded(rows)) => rows,
        Err(_) => return GuardedHistoryOutcome::Unreadable,
    };
    if rows != expected || index >= rows.len() { return GuardedHistoryOutcome::Conflict; }
    if !current() { return GuardedHistoryOutcome::Stale; }
    #[cfg(windows)]
    if rows[index].contains('\0') { return GuardedHistoryOutcome::Failed; }
    match backend.write_text_if(&rows[index], current) {
        Ok(true) => GuardedHistoryOutcome::Updated,
        Ok(false) => GuardedHistoryOutcome::Stale,
        Err(_) => GuardedHistoryOutcome::Failed,
    }
}

/// Remove the history entry at `index` from the file at `path`.
pub fn remove_entry(path: &str, index: usize) -> anyhow::Result<()> {
    update_history_file(path, |history| {
        Ok((index < history.len())
            .then(|| history.remove(index))
            .is_some())
    })
    .map(|_| ())
}

/// Remove one entry only if the complete current history still equals the
/// caller's captured snapshot.
pub fn remove_entry_if_unchanged(
    path: &str,
    expected: &VecDeque<String>,
    index: usize,
) -> anyhow::Result<CheckedHistoryUpdate> {
    let mut outcome = CheckedHistoryUpdate::Conflict;
    update_history_file(path, |current| {
        if current != expected || index >= current.len() {
            return Ok(false);
        }
        current.remove(index);
        outcome = CheckedHistoryUpdate::Updated;
        Ok(true)
    })?;
    Ok(outcome)
}

/// Clear the clipboard history file at `path`.
pub fn clear_history_file(path: &str) -> anyhow::Result<()> {
    update_history_file(path, |history| {
        history.clear();
        Ok(true)
    })
    .map(|_| ())
}

fn update_history_file(
    path: &str,
    mutate: impl FnOnce(&mut VecDeque<String>) -> anyhow::Result<bool>,
) -> anyhow::Result<VecDeque<String>> {
    let _transaction = clipboard_transaction_guard();
    let mut history = load_history(path)?;
    if mutate(&mut history)? {
        let list: Vec<_> = history.iter().cloned().collect();
        save_json_atomic_replaceable(path, &list)?;
        bump_clipboard_version();
    }
    Ok(history)
}

fn clipboard_transaction_guard() -> MutexGuard<'static, ()> {
    CLIPBOARD_TRANSACTION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub fn clipboard_version() -> u64 {
    CLIPBOARD_VERSION.load(Ordering::SeqCst)
}

fn bump_clipboard_version() {
    CLIPBOARD_VERSION.fetch_add(1, Ordering::SeqCst);
}

pub struct ClipboardPlugin {
    max_entries: usize,
    path: String,
    history: Arc<Mutex<VecDeque<String>>>,
    #[allow(dead_code)]
    watcher: Option<JsonWatcher>,
}

#[derive(serde::Serialize, serde::Deserialize, Clone)]
pub struct ClipboardPluginSettings {
    pub max_entries: usize,
}

impl Default for ClipboardPluginSettings {
    fn default() -> Self {
        Self { max_entries: 20 }
    }
}

impl ClipboardPlugin {
    /// Create a new plugin keeping up to `max_entries` in history.
    pub fn new(max_entries: usize) -> Self {
        let path = CLIPBOARD_FILE.to_string();
        let history = Arc::new(Mutex::new(load_history(&path).unwrap_or_else(|error| {
            tracing::error!(%error, "clipboard history is invalid; retaining a temporary empty view");
            VecDeque::new()
        })));
        let history_clone = history.clone();
        let watch_path = path.clone();
        let watcher = watch_json(&watch_path, {
            let watch_path = watch_path.clone();
            move || {
                if let Ok(list) = load_history(&watch_path) {
                    if let Ok(mut lock) = history_clone.lock() {
                        *lock = list;
                    }
                    bump_clipboard_version();
                }
            }
        })
        .ok();
        Self {
            max_entries,
            path,
            history,
            watcher,
        }
    }

    fn update_history(&self) -> VecDeque<String> {
        self.update_history_with(|| {
            if std::env::var("ML_SKIP_CLIPBOARD_SYNC").is_ok() {
                Ok(ClipboardRead::NonText)
            } else {
                read_clipboard_briefly()
            }
        })
    }

    fn update_history_with(
        &self,
        read: impl FnOnce() -> Result<ClipboardRead, ClipboardError>,
    ) -> VecDeque<String> {
        let snapshot = read();
        let Ok(mut history) = self.history.lock() else {
            return VecDeque::new();
        };
        let text = match snapshot {
            Ok(ClipboardRead::Ordinary(text)) => text,
            Ok(ClipboardRead::Private | ClipboardRead::NonText) => return history.clone(),
            Err(error) => {
                tracing::debug!(%error, "clipboard history read skipped");
                return history.clone();
            }
        };
        if history.front() != Some(&text) {
            let result = update_history_file(&self.path, |next| {
                if let Some(position) = next.iter().position(|item| item == &text) {
                    next.remove(position);
                }
                next.push_front(text);
                while next.len() > self.max_entries {
                    next.pop_back();
                }
                Ok(true)
            });
            match result {
                Ok(committed) => *history = committed,
                Err(error) => tracing::error!(%error, "clipboard history update skipped"),
            }
        }
        history.clone()
    }
}

impl Default for ClipboardPlugin {
    fn default() -> Self {
        Self::new(20)
    }
}

/// Stock bare opener without constructing the clipboard watcher.
pub fn bare_history_opener(query: &str) -> Option<Action> {
    crate::common::strip_prefix_ci(query, "cb")?;
    let rest = crate::common::strip_prefix_ci(query.trim(), "cb")?;
    rest.is_empty().then(|| Action { label: "cb: edit clipboard".into(), desc: "Clipboard".into(), action: "clipboard:dialog".into(), args: None })
}

impl Plugin for ClipboardPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        const PREFIX: &str = "cb";
        if crate::common::strip_prefix_ci(query, PREFIX).is_none() {
            return Vec::new();
        }

        let trimmed = query.trim();
        if let Some(action) = bare_history_opener(query) { return vec![action]; }

        if let Some(rest) = crate::common::strip_prefix_ci(trimmed, "cb clear")
            && rest.is_empty()
        {
            return vec![Action {
                label: "Clear clipboard history".into(),
                desc: "Clipboard".into(),
                action: "clipboard:clear".into(),
                args: None,
            }];
        }

        if let Some(rest) = crate::common::strip_prefix_ci(trimmed, "cb list")
            && rest.is_empty()
        {
            let history = self.update_history();
            return history
                .iter()
                .enumerate()
                .map(|(idx, entry)| Action {
                    label: entry.clone(),
                    desc: "Clipboard".into(),
                    action: format!("clipboard:copy:{idx}"),
                    args: None,
                })
                .collect();
        }

        let filter = trimmed[PREFIX.len()..].trim().to_lowercase();
        let history = self.update_history();
        history
            .iter()
            .enumerate()
            .filter(|(_, entry)| entry.to_lowercase().contains(&filter))
            .map(|(idx, entry)| Action {
                label: entry.clone(),
                desc: "Clipboard".into(),
                action: format!("clipboard:copy:{idx}"),
                args: None,
            })
            .collect()
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Provides clipboard history search (prefix: `cb`)"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        vec![
            Action {
                label: "cb".into(),
                desc: "Clipboard".into(),
                action: "query:cb".into(),
                args: None,
            },
            Action {
                label: "cb list".into(),
                desc: "Clipboard".into(),
                action: "query:cb list".into(),
                args: None,
            },
            Action {
                label: "cb clear".into(),
                desc: "Clipboard".into(),
                action: "query:cb clear".into(),
                args: None,
            },
        ]
    }

    fn default_settings(&self) -> Option<serde_json::Value> {
        serde_json::to_value(ClipboardPluginSettings {
            max_entries: self.max_entries,
        })
        .ok()
    }

    fn apply_settings(&mut self, value: &serde_json::Value) {
        if let Ok(s) = serde_json::from_value::<ClipboardPluginSettings>(value.clone()) {
            self.max_entries = s.max_entries;
        }
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui, value: &mut serde_json::Value) {
        let mut cfg: ClipboardPluginSettings =
            serde_json::from_value(value.clone()).unwrap_or_default();
        let response = labeled_form_row(ui, "Clipboard limit", |ui| {
            ui.add(egui::DragValue::new(&mut cfg.max_entries).range(1..=200))
        });
        crate::settings_editor::render::observe_scoped_settings_navigation_response(
            ui,
            &response,
            "plugin.clipboard.max_entries",
            crate::gui::jump_mode::TargetKind::TextEntry,
        );
        match serde_json::to_value(&cfg) {
            Ok(v) => *value = v,
            Err(e) => tracing::error!("failed to serialize clipboard settings: {e}"),
        }
        self.max_entries = cfg.max_entries;
    }
}

#[cfg(test)]
mod persistence_tests {
    use super::*;

    #[test]
    fn protected_clipboard_history_skips_only_the_marked_item() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clipboard.json");
        let path_str = path.to_str().unwrap();
        let baseline = VecDeque::from(["previous ordinary item".to_owned()]);
        save_history(path_str, &baseline).unwrap();
        let original_bytes = std::fs::read(&path).unwrap();
        let new_plugin = || ClipboardPlugin {
            max_entries: 4,
            path: path_str.to_owned(),
            history: Arc::new(Mutex::new(load_history(path_str).unwrap())),
            watcher: None,
        };

        let plugin = new_plugin();
        assert_eq!(
            plugin.update_history_with(|| Ok(ClipboardRead::Private)),
            baseline
        );
        assert_eq!(std::fs::read(&path).unwrap(), original_bytes);
        drop(plugin);
        let restarted = new_plugin();
        assert_eq!(
            restarted.update_history_with(|| Ok(ClipboardRead::Private)),
            baseline
        );
        assert_eq!(std::fs::read(&path).unwrap(), original_bytes);

        let ordinary = "identical text in an unmarked synthetic clipboard item";
        let admitted =
            restarted.update_history_with(|| Ok(ClipboardRead::Ordinary(ordinary.into())));
        assert_eq!(admitted.front().map(String::as_str), Some(ordinary));
        assert_eq!(load_history(path_str).unwrap(), admitted);
        assert_eq!(admitted.back(), baseline.back());
    }

    #[test]
    fn jump_mode_clipboard_checked_persistence_rejects_stale_snapshots() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clipboard.json");
        let path_str = path.to_str().unwrap();
        let expected = VecDeque::from(["first private value".to_owned(), "second".to_owned()]);
        save_history(path_str, &expected).unwrap();

        let external = VecDeque::from([
            "external insertion".to_owned(),
            "first private value".to_owned(),
            "second".to_owned(),
        ]);
        save_history(path_str, &external).unwrap();
        let external_bytes = std::fs::read(&path).unwrap();

        assert_eq!(
            save_history_if_unchanged(
                path_str,
                &expected,
                &VecDeque::from(["replacement".to_owned(), "second".to_owned()]),
            )
            .unwrap(),
            CheckedHistoryUpdate::Conflict,
        );
        assert_eq!(
            remove_entry_if_unchanged(path_str, &expected, 0).unwrap(),
            CheckedHistoryUpdate::Conflict,
        );
        assert_eq!(std::fs::read(&path).unwrap(), external_bytes);

        assert_eq!(
            save_history_if_unchanged(path_str, &external, &expected).unwrap(),
            CheckedHistoryUpdate::Updated,
        );
        assert_eq!(
            remove_entry_if_unchanged(path_str, &expected, 0).unwrap(),
            CheckedHistoryUpdate::Updated,
        );
        assert_eq!(
            load_history(path_str).unwrap(),
            VecDeque::from(["second".to_owned()]),
        );
    }

    #[test]
    fn missing_initializes_but_malformed_rejects_mutations_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("clipboard.json");
        let path_str = path.to_str().unwrap();
        save_history(path_str, &VecDeque::from(["first".to_string()])).unwrap();
        assert_eq!(load_history(path_str).unwrap().len(), 1);

        let invalid = b"not clipboard history";
        std::fs::write(&path, invalid).unwrap();
        assert!(remove_entry(path_str, 0).is_err());
        assert!(clear_history_file(path_str).is_err());
        assert!(save_history(path_str, &VecDeque::new()).is_err());
        assert_eq!(std::fs::read(path).unwrap(), invalid);
    }
}
