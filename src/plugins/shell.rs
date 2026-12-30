use crate::actions::Action;
use crate::common::persistence::{LoadState, PersistenceError, load_json, save_json_atomic};
use crate::plugin::Plugin;
use eframe::egui;
use fuzzy_matcher::FuzzyMatcher;
use fuzzy_matcher::skim::SkimMatcherV2;
use once_cell::sync::Lazy;
use serde::{Deserialize, Serialize};
use std::path::Path;
use std::sync::{
    Mutex, MutexGuard,
    atomic::{AtomicBool, AtomicU64, Ordering},
};

pub const SHELL_CMDS_FILE: &str = "shell_cmds.json";

#[derive(Debug, Serialize, Deserialize, Clone, PartialEq, Eq)]
pub struct ShellCmdEntry {
    pub name: String,
    pub args: String,
    /// When false this command will not be suggested when typing `sh <query>`.
    #[serde(default = "default_autocomplete")]
    pub autocomplete: bool,
    #[serde(default)]
    pub keep_open: bool,
}

#[derive(Serialize, Deserialize, Clone, Default)]
pub struct ShellPluginSettings {
    pub open_in_wezterm: bool,
}

static USE_WEZTERM: AtomicBool = AtomicBool::new(false);
static SHELL_VERSION: AtomicU64 = AtomicU64::new(0);
static SHELL_TRANSACTION: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

pub fn shell_version() -> u64 {
    SHELL_VERSION.load(Ordering::Acquire)
}

pub fn use_wezterm() -> bool {
    USE_WEZTERM.load(Ordering::Relaxed)
}

fn default_autocomplete() -> bool {
    true
}

/// Load saved shell commands from `path`.
pub fn load_shell_cmds(path: &str) -> anyhow::Result<Vec<ShellCmdEntry>> {
    match load_shell_cmds_typed(path)? {
        LoadState::Missing | LoadState::Empty => Ok(Vec::new()),
        LoadState::Loaded(commands) => Ok(commands),
    }
}

pub fn load_shell_cmds_typed(
    path: impl AsRef<Path>,
) -> Result<LoadState<Vec<ShellCmdEntry>>, PersistenceError> {
    load_json(path)
}

/// Save the list of shell command entries to `path`.
pub fn save_shell_cmds(path: &str, cmds: &[ShellCmdEntry]) -> anyhow::Result<()> {
    replace_shell_cmds(path, cmds.to_vec()).map(|_| ())
}

pub fn replace_shell_cmds(
    path: &str,
    replacement: Vec<ShellCmdEntry>,
) -> anyhow::Result<Vec<ShellCmdEntry>> {
    update_shell_cmds(path, move |commands| {
        *commands = replacement;
        Ok(true)
    })
}

pub fn update_shell_cmds(
    path: &str,
    mutate: impl FnOnce(&mut Vec<ShellCmdEntry>) -> anyhow::Result<bool>,
) -> anyhow::Result<Vec<ShellCmdEntry>> {
    update_shell_cmds_with_save(path, mutate, |path, commands| {
        save_json_atomic(path, commands).map_err(Into::into)
    })
}

/// A typed view alongside the original JSON, including fields unknown to this
/// version of the application.
#[derive(Clone, Debug, Default)]
pub struct ShellCmdSnapshot {
    entries: Vec<ShellCmdEntry>,
    raw: Vec<serde_json::Value>,
}

impl ShellCmdSnapshot {
    pub fn entries(&self) -> &[ShellCmdEntry] {
        &self.entries
    }
}

pub fn load_shell_cmd_snapshot(path: &str) -> anyhow::Result<ShellCmdSnapshot> {
    let raw: Vec<serde_json::Value> = match load_json(path)? {
        LoadState::Missing | LoadState::Empty => Vec::new(),
        LoadState::Loaded(raw) => raw,
    };
    let entries = raw
        .iter()
        .cloned()
        .map(serde_json::from_value)
        .collect::<Result<Vec<ShellCmdEntry>, _>>()?;
    anyhow::ensure!(
        raw.iter().all(serde_json::Value::is_object),
        "Expected command objects"
    );
    Ok(ShellCmdSnapshot { entries, raw })
}

/// A reviewed row and its original ordering. Duplicate legacy entries can only
/// be changed while the original list is still intact.
#[derive(Clone, Debug)]
pub struct ShellCmdBaseline {
    snapshot: ShellCmdSnapshot,
    index: usize,
}

impl ShellCmdBaseline {
    pub fn new(snapshot: &ShellCmdSnapshot, index: usize) -> Option<Self> {
        snapshot.entries.get(index)?;
        Some(Self {
            snapshot: snapshot.clone(),
            index,
        })
    }

    pub fn entry(&self) -> &ShellCmdEntry {
        &self.snapshot.entries[self.index]
    }

    fn locate(&self, current: &ShellCmdSnapshot) -> anyhow::Result<usize> {
        if current.raw == self.snapshot.raw {
            return Ok(self.index);
        }
        let expected = &self.snapshot.raw[self.index];
        let unique_index = |entries: &[serde_json::Value]| {
            let mut matches = entries
                .iter()
                .enumerate()
                .filter(|(_, entry)| *entry == expected);
            let (index, _) = matches.next()?;
            matches.next().is_none().then_some(index)
        };
        anyhow::ensure!(
            unique_index(&self.snapshot.raw).is_some(),
            "The command list changed. Refresh and review the command again."
        );
        unique_index(&current.raw).ok_or_else(|| {
            anyhow::anyhow!("The command changed or was removed. Refresh and review it again.")
        })
    }
}

/// Apply one reviewed editor operation against the latest persisted commands.
/// An absent baseline adds a command. A missing replacement removes the row.
pub fn apply_shell_cmd_edit(
    path: &str,
    baseline: Option<&ShellCmdBaseline>,
    replacement: Option<ShellCmdEntry>,
) -> anyhow::Result<ShellCmdSnapshot> {
    apply_shell_cmd_edit_checked(path, baseline, replacement, || true)
}

/// Recheck the editor's operation authority while holding the transaction lock
/// immediately before writing.
pub fn apply_shell_cmd_edit_checked(
    path: &str,
    baseline: Option<&ShellCmdBaseline>,
    replacement: Option<ShellCmdEntry>,
    authorized: impl Fn() -> bool,
) -> anyhow::Result<ShellCmdSnapshot> {
    if let Some(entry) = &replacement {
        anyhow::ensure!(
            !entry.name.trim().is_empty() && !entry.args.trim().is_empty(),
            "Both fields required"
        );
    }
    let _transaction = shell_transaction_guard();
    anyhow::ensure!(
        authorized(),
        "The shell command editor is no longer active."
    );
    let current = load_shell_cmd_snapshot(path)?;
    edit_locked(path, current, baseline, replacement, authorized)
}

fn edit_locked(
    path: &str,
    mut current: ShellCmdSnapshot,
    baseline: Option<&ShellCmdBaseline>,
    replacement: Option<ShellCmdEntry>,
    authorized: impl Fn() -> bool,
) -> anyhow::Result<ShellCmdSnapshot> {
    match (baseline, replacement) {
        (Some(baseline), Some(entry)) => {
            let index = baseline.locate(&current)?;
            if current.entries[index] == entry {
                return Ok(current);
            }
            let updated = serde_json::to_value(&entry)?;
            let fields = updated
                .as_object()
                .ok_or_else(|| anyhow::anyhow!("Expected command object"))?;
            current.raw[index]
                .as_object_mut()
                .ok_or_else(|| anyhow::anyhow!("Expected command object"))?
                .extend(fields.clone());
            current.entries[index] = entry;
        }
        (Some(baseline), None) => {
            let index = baseline.locate(&current)?;
            current.raw.remove(index);
            current.entries.remove(index);
        }
        (None, Some(entry)) => {
            current.raw.push(serde_json::to_value(&entry)?);
            current.entries.push(entry);
        }
        (None, None) => anyhow::bail!("No command selected"),
    }
    anyhow::ensure!(
        authorized(),
        "The shell command editor is no longer active."
    );
    save_json_atomic(path, &current.raw)?;
    SHELL_VERSION.fetch_add(1, Ordering::Release);
    Ok(current)
}

fn update_shell_cmds_with_save(
    path: &str,
    mutate: impl FnOnce(&mut Vec<ShellCmdEntry>) -> anyhow::Result<bool>,
    save: impl FnOnce(&str, &[ShellCmdEntry]) -> anyhow::Result<()>,
) -> anyhow::Result<Vec<ShellCmdEntry>> {
    let _transaction = shell_transaction_guard();
    let mut commands = load_shell_cmds(path)?;
    if mutate(&mut commands)? {
        save(path, &commands)?;
        SHELL_VERSION.fetch_add(1, Ordering::Release);
    }
    Ok(commands)
}

fn shell_transaction_guard() -> MutexGuard<'static, ()> {
    SHELL_TRANSACTION
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Append a new saved command to `path` if the name is unique.
pub fn append_shell_cmd(path: &str, name: &str, args: &str) -> anyhow::Result<()> {
    let name = name.to_owned();
    let args = args.to_owned();
    update_shell_cmds(path, move |commands| {
        if commands.iter().any(|command| command.name == name) {
            return Ok(false);
        }
        commands.push(ShellCmdEntry {
            name,
            args,
            autocomplete: true,
            keep_open: false,
        });
        Ok(true)
    })?;
    Ok(())
}

/// Remove the command identified by `name` from `path`.
pub fn remove_shell_cmd(path: &str, name: &str) -> anyhow::Result<()> {
    let name = name.to_owned();
    update_shell_cmds(path, move |commands| {
        let Some(position) = commands.iter().position(|command| command.name == name) else {
            return Ok(false);
        };
        commands.remove(position);
        Ok(true)
    })?;
    Ok(())
}

/// The display action is a legacy wire format. Keep the operation separate so
/// command text such as "dialog" or "remove:foo" stays literal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShellSearchRow {
    action: Action,
    command: crate::commands::ShellCommand,
}

impl ShellSearchRow {
    pub fn action(&self) -> &Action {
        &self.action
    }
    pub fn command(&self) -> &crate::commands::ShellCommand {
        &self.command
    }

    fn new(label: String, action: String, command: crate::commands::ShellCommand) -> Self {
        Self {
            action: Action {
                label,
                desc: "Shell".into(),
                action,
                args: None,
            },
            command,
        }
    }

    fn run(label: String, command: &str, keep_open: bool) -> Self {
        let prefix = if keep_open { "shell_keep:" } else { "shell:" };
        Self::new(
            label,
            format!("{prefix}{command}"),
            crate::commands::ShellCommand::Run {
                command: command.to_owned(),
                keep_open,
            },
        )
    }
}

/// Pure projection for worker-loaded snapshots and the synchronous plugin.
pub fn project_shell_search(query: &str, entries: &[ShellCmdEntry]) -> Vec<ShellSearchRow> {
    shell_rows(query, || Some(entries))
}

fn shell_rows<T: AsRef<[ShellCmdEntry]>>(
    query: &str,
    load: impl FnOnce() -> Option<T>,
) -> Vec<ShellSearchRow> {
    use crate::commands::ShellCommand;
    use crate::common::strip_prefix_ci;
    let trimmed = query.trim();
    if trimmed.eq_ignore_ascii_case("sh") {
        return vec![ShellSearchRow::new(
            "sh: edit saved commands".into(),
            "shell:dialog".into(),
            ShellCommand::Dialog,
        )];
    }
    let Some(cmd) = strip_prefix_ci(trimmed, "sh ") else {
        return Vec::new();
    };
    if let Some(rest) = strip_prefix_ci(trimmed, "sh add ")
        && let Some((name, args)) = rest.trim().split_once(' ')
    {
        let (name, args) = (name.trim(), args.trim());
        if !name.is_empty() && !args.is_empty() {
            return vec![ShellSearchRow::new(
                format!("Add shell command {name}"),
                format!("shell:add:{name}|{args}"),
                ShellCommand::Add {
                    name: name.into(),
                    args: args.into(),
                },
            )];
        }
    }
    let arg = cmd.trim();
    if arg.is_empty() {
        return Vec::new();
    }
    if let Some(list) = load() {
        let list = list.as_ref();
        let matcher = SkimMatcherV2::default();
        let removing = strip_prefix_ci(trimmed, "sh rm");
        if let Some(rest) = removing.or_else(|| strip_prefix_ci(trimmed, "sh list")) {
            let filter = rest.trim();
            return list
                .iter()
                .filter(|entry| {
                    (removing.is_some() && filter.is_empty())
                        || matcher.fuzzy_match(&entry.name, filter).is_some()
                        || matcher.fuzzy_match(&entry.args, filter).is_some()
                })
                .map(|entry| {
                    if removing.is_some() {
                        ShellSearchRow::new(
                            format!("Remove shell command {}", entry.name),
                            format!("shell:remove:{}", entry.name),
                            ShellCommand::Remove {
                                name: entry.name.clone(),
                            },
                        )
                    } else {
                        ShellSearchRow::run(entry.name.clone(), &entry.args, entry.keep_open)
                    }
                })
                .collect();
        }
        let mut best: Option<(&ShellCmdEntry, i64)> = None;
        for entry in list.iter().filter(|e| e.autocomplete) {
            if let Some(score) = matcher.fuzzy_match(&entry.name, arg)
                && best.is_none_or(|(_, previous)| score > previous)
            {
                best = Some((entry, score));
            }
        }
        if let Some((entry, _)) = best {
            return vec![ShellSearchRow::run(
                format!("Run {}", entry.name),
                &entry.args,
                entry.keep_open,
            )];
        }
    }
    vec![ShellSearchRow::run(format!("Run `{arg}`"), arg, false)]
}

/// Bind a Search effect to its reviewed projection, including the original
/// JSON. In particular a deleted autocomplete result must never become a raw
/// command, and two identical legacy remove rows still mean the first name.
pub fn execute_shell_search_checked(
    path: &str,
    query: &str,
    snapshot: &ShellCmdSnapshot,
    row: &ShellSearchRow,
    current: impl Fn() -> bool,
    claim: impl FnOnce() -> bool,
    launch: impl FnOnce(&str, bool) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    use crate::commands::ShellCommand;
    let _transaction = shell_transaction_guard();
    anyhow::ensure!(current(), "Shell request superseded.");
    let disk = load_shell_cmd_snapshot(path)?;
    anyhow::ensure!(
        snapshot.raw == disk.raw && project_shell_search(query, disk.entries()).contains(row),
        "Saved shell commands changed. Review the results again."
    );
    anyhow::ensure!(
        current() && claim() && current(),
        "Shell request superseded."
    );
    match row.command() {
        ShellCommand::Run { command, keep_open } => launch(command, *keep_open),
        ShellCommand::Add { name, args } => {
            if disk.entries.iter().any(|entry| entry.name == *name) {
                return Ok(());
            }
            let entry = ShellCmdEntry {
                name: name.clone(),
                args: args.clone(),
                autocomplete: true,
                keep_open: false,
            };
            edit_locked(path, disk, None, Some(entry), current).map(drop)
        }
        ShellCommand::Remove { name } => {
            let baseline = snapshot
                .entries
                .iter()
                .position(|entry| entry.name == *name)
                .and_then(|index| ShellCmdBaseline::new(snapshot, index))
                .ok_or_else(|| anyhow::anyhow!("Saved shell command missing."))?;
            edit_locked(path, disk, Some(&baseline), None, current).map(drop)
        }
        _ => anyhow::bail!("Unsupported shell search operation."),
    }
}

pub struct ShellPlugin;

impl Plugin for ShellPlugin {
    fn search(&self, query: &str) -> Vec<Action> {
        shell_rows(query, || load_shell_cmds(SHELL_CMDS_FILE).ok())
            .into_iter()
            .map(|row| row.action)
            .collect()
    }

    fn name(&self) -> &str {
        <Self as crate::plugin::BuiltinIdentity>::ID
    }

    fn description(&self) -> &str {
        "Run arbitrary shell commands (prefix: `sh`; type `sh` to edit presets)"
    }

    fn capabilities(&self) -> &[&str] {
        &["search"]
    }

    fn commands(&self) -> Vec<Action> {
        vec![
            Action {
                label: "sh".into(),
                desc: "Shell".into(),
                action: "query:sh".into(),
                args: None,
            },
            Action {
                label: "sh add".into(),
                desc: "Shell".into(),
                action: "query:sh add ".into(),
                args: None,
            },
            Action {
                label: "sh rm".into(),
                desc: "Shell".into(),
                action: "query:sh rm ".into(),
                args: None,
            },
            Action {
                label: "sh list".into(),
                desc: "Shell".into(),
                action: "query:sh list".into(),
                args: None,
            },
        ]
    }

    fn default_settings(&self) -> Option<serde_json::Value> {
        serde_json::to_value(ShellPluginSettings::default()).ok()
    }

    fn apply_settings(&mut self, value: &serde_json::Value) {
        if let Ok(cfg) = serde_json::from_value::<ShellPluginSettings>(value.clone()) {
            USE_WEZTERM.store(cfg.open_in_wezterm, Ordering::Relaxed);
        }
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui, value: &mut serde_json::Value) {
        let mut cfg: ShellPluginSettings =
            serde_json::from_value(value.clone()).unwrap_or_default();
        let response = ui.checkbox(&mut cfg.open_in_wezterm, "Open commands in WezTerm");
        crate::settings_editor::render::observe_scoped_settings_navigation_response(
            ui,
            &response,
            "plugin.shell.open_in_wezterm",
            crate::gui::jump_mode::TargetKind::Checkbox,
        );
        USE_WEZTERM.store(cfg.open_in_wezterm, Ordering::Relaxed);
        match serde_json::to_value(&cfg) {
            Ok(v) => *value = v,
            Err(e) => tracing::error!("failed to serialize shell settings: {e}"),
        }
    }
}

#[cfg(test)]
mod persistence_tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    static TEST_MUTEX: Lazy<Mutex<()>> = Lazy::new(|| Mutex::new(()));

    fn command(name: &str) -> ShellCmdEntry {
        ShellCmdEntry {
            name: name.into(),
            args: format!("echo {name}"),
            autocomplete: true,
            keep_open: false,
        }
    }

    #[test]
    fn shell_search_preserves_order_filters_and_literal_operations() {
        use crate::commands::ShellCommand;
        let mut first = command("same");
        first.args = "dialog".into();
        first.keep_open = true;
        let mut last = command("hidden");
        last.autocomplete = false;
        last.args = "remove:other".into();
        let entries = [first, command("same"), last];
        let project = |q| project_shell_search(q, &entries);
        assert_eq!(project(" SH ")[0].command(), &ShellCommand::Dialog);
        assert_eq!(
            project("sh list")
                .iter()
                .map(|row| row.action().label.as_str())
                .collect::<Vec<_>>(),
            ["same", "same", "hidden"]
        );
        assert_eq!(
            project("sh list dlg")[0].action().action,
            "shell_keep:dialog"
        );
        assert_eq!(
            project("sh rm other")[0].action().action,
            "shell:remove:hidden"
        );
        assert_eq!(
            project("sh same")[0].command(),
            &ShellCommand::Run {
                command: "dialog".into(),
                keep_open: true
            }
        );
        assert_eq!(
            project("sh hidden")[0].command(),
            &ShellCommand::Run {
                command: "hidden".into(),
                keep_open: false
            }
        );
        assert_eq!(
            project("sh list hidden")[0].command(),
            &ShellCommand::Run {
                command: "remove:other".into(),
                keep_open: false
            }
        );
        assert_eq!(
            project("sh add a|b one|two")[0].command(),
            &ShellCommand::Add {
                name: "a|b".into(),
                args: "one|two".into()
            }
        );
        for literal in ["dialog", "taskmgr", "remove:x", "add:a|b"] {
            let row = project_shell_search(&format!("sh {literal}"), &[]).remove(0);
            assert_eq!(
                row.command(),
                &ShellCommand::Run {
                    command: literal.into(),
                    keep_open: false
                }
            );
        }
        assert!(project("shfoo").is_empty());
    }

    #[test]
    fn shell_search_checked_mutations_preserve_extensions_and_duplicate_semantics() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("commands.json");
        let path = path.to_str().unwrap();
        std::fs::write(
            path,
            r#"[{"name":"a","args":"first"},{"name":"a","args":"second","unknown":2}]"#,
        )
        .unwrap();
        let apply = |query| {
            let snapshot = load_shell_cmd_snapshot(path).unwrap();
            let row = project_shell_search(query, snapshot.entries()).remove(0);
            execute_shell_search_checked(
                path,
                query,
                &snapshot,
                &row,
                || true,
                || true,
                |_, _| panic!("unexpected launch"),
            )
            .unwrap();
            load_shell_cmd_snapshot(path).unwrap()
        };
        let before = std::fs::read(path).unwrap();
        assert_eq!(apply("sh add a other").entries().len(), 2);
        assert_eq!(std::fs::read(path).unwrap(), before);
        let added = apply("sh add new one|two");
        assert_eq!(
            added.entries()[2],
            ShellCmdEntry {
                name: "new".into(),
                args: "one|two".into(),
                autocomplete: true,
                keep_open: false
            }
        );
        let removed = apply("sh rm a");
        assert_eq!(removed.entries().len(), 2);
        assert_eq!(removed.entries()[0].args, "second");
        assert_eq!(removed.raw[0]["unknown"], 2);
    }

    #[test]
    fn shell_search_rechecks_claim_snapshot_and_write_authority() {
        use std::cell::Cell;
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("commands.json");
        let path = path.to_str().unwrap();
        let original = r#"[{"name":"one","args":"dialog","keep_open":true}]"#;
        std::fs::write(path, original).unwrap();
        let snapshot = load_shell_cmd_snapshot(path).unwrap();
        let row = project_shell_search("sh one", snapshot.entries()).remove(0);
        let claimed = Cell::new(false);
        let calls = Cell::new(0);
        let run = |query: &str| {
            execute_shell_search_checked(
                path,
                query,
                &snapshot,
                &row,
                || true,
                || !claimed.replace(true),
                |text, keep| {
                    calls.set(calls.get() + 1);
                    assert_eq!(text, "dialog");
                    assert!(keep);
                    Ok(())
                },
            )
        };
        assert!(run("sh another").is_err());
        assert!(run("sh one").is_ok());
        assert!(run("sh one").is_err());
        let remove = project_shell_search("sh rm one", snapshot.entries()).remove(0);
        let checks = Cell::new(0);
        assert!(
            execute_shell_search_checked(
                path,
                "sh rm one",
                &snapshot,
                &remove,
                || {
                    checks.set(checks.get() + 1);
                    checks.get() < 4
                },
                || true,
                |_, _| panic!("unexpected launch")
            )
            .is_err()
        );
        assert_eq!(std::fs::read_to_string(path).unwrap(), original);
        for changed in [
            "[]",
            r#"[{"name":"one","args":"changed"}]"#,
            r#"[{"name":"one","args":"dialog","keep_open":true,"extension":true}]"#,
            "broken",
        ] {
            std::fs::write(path, changed).unwrap();
            claimed.set(false);
            assert!(run("sh one").is_err());
            assert!(!claimed.get());
            assert!(
                execute_shell_search_checked(
                    path,
                    "sh rm one",
                    &snapshot,
                    &remove,
                    || true,
                    || true,
                    |_, _| panic!("unexpected launch")
                )
                .is_err()
            );
            assert_eq!(std::fs::read_to_string(path).unwrap(), changed);
        }
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn reviewed_edits_preserve_unrelated_changes_and_flags() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("commands.json");
        let path = path.to_str().unwrap();
        let original = ShellCmdEntry {
            name: "旧 command".into(),
            args: "echo café\nsecond line".into(),
            autocomplete: false,
            keep_open: true,
        };
        save_shell_cmds(path, &[original.clone()]).unwrap();
        let baseline = ShellCmdBaseline::new(&load_shell_cmd_snapshot(path).unwrap(), 0).unwrap();
        append_shell_cmd(path, "other", "echo other").unwrap();
        let replacement = ShellCmdEntry {
            name: "新 command".into(),
            ..original.clone()
        };
        let version = shell_version();
        let committed =
            apply_shell_cmd_edit(path, Some(&baseline), Some(replacement.clone())).unwrap();
        assert_eq!(shell_version(), version + 1);
        assert_eq!(committed.entries()[0], replacement);
        assert_eq!(committed.entries()[1], command("other"));
        let bytes = std::fs::read(path).unwrap();
        let version = shell_version();
        assert!(apply_shell_cmd_edit(path, Some(&baseline), None).is_err());
        assert!(apply_shell_cmd_edit(path, Some(&baseline), Some(original)).is_err());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        assert_eq!(shell_version(), version);
    }

    #[test]
    fn reviewed_operations_handle_missing_malformed_and_ambiguous_rows() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("commands.json");
        let path = path.to_str().unwrap();
        let row = command("duplicate");
        assert!(load_shell_cmds(path).unwrap().is_empty());
        apply_shell_cmd_edit(path, None, Some(row.clone())).unwrap();
        apply_shell_cmd_edit(path, None, Some(row.clone())).unwrap();
        let baseline = ShellCmdBaseline::new(&load_shell_cmd_snapshot(path).unwrap(), 0).unwrap();
        append_shell_cmd(path, "other", "echo other").unwrap();
        let version = shell_version();
        assert!(apply_shell_cmd_edit(path, Some(&baseline), None).is_err());
        assert_eq!(shell_version(), version);
        let current = ShellCmdBaseline::new(&load_shell_cmd_snapshot(path).unwrap(), 1).unwrap();
        let remaining = apply_shell_cmd_edit(path, Some(&current), None).unwrap();
        assert_eq!(remaining.entries(), &[row, command("other")]);
        std::fs::write(path, b"{ invalid").unwrap();
        let version = shell_version();
        assert!(apply_shell_cmd_edit(path, None, Some(command("new"))).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"{ invalid");
        assert_eq!(shell_version(), version);
    }

    #[test]
    fn reviewed_operations_preserve_unknown_fields_and_reject_changed_raw_rows() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("commands.json");
        let path = path.to_str().unwrap();
        std::fs::write(path, r#"[{"name":"旧","args":"echo old","future":{"x":1}},{"name":"other","args":"echo other","extra":42}]"#).unwrap();
        let snapshot = load_shell_cmd_snapshot(path).unwrap();
        assert!(snapshot.entries()[0].autocomplete);
        assert!(!snapshot.entries()[0].keep_open);
        let baseline = ShellCmdBaseline::new(&snapshot, 0).unwrap();
        let replacement = ShellCmdEntry {
            args: "echo 新".into(),
            ..baseline.entry().clone()
        };
        apply_shell_cmd_edit(path, Some(&baseline), Some(replacement)).unwrap();
        let mut raw: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(raw[0]["future"]["x"], 1);
        assert_eq!(raw[1]["extra"], 42);
        assert!(raw[1].get("autocomplete").is_none());
        let baseline = ShellCmdBaseline::new(&load_shell_cmd_snapshot(path).unwrap(), 0).unwrap();
        raw[0]["future"]["x"] = 2.into();
        std::fs::write(path, serde_json::to_vec(&raw).unwrap()).unwrap();
        let bytes = std::fs::read(path).unwrap();
        assert!(apply_shell_cmd_edit(path, Some(&baseline), None).is_err());
        assert_eq!(std::fs::read(path).unwrap(), bytes);
    }

    #[test]
    fn reviewed_operation_rechecks_authority_before_write() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("commands.json");
        let path = path.to_str().unwrap();
        save_shell_cmds(path, &[command("saved")]).unwrap();
        let bytes = std::fs::read(path).unwrap();
        let version = shell_version();
        let calls = std::cell::Cell::new(0);
        let result = apply_shell_cmd_edit_checked(path, None, Some(command("new")), || {
            calls.set(calls.get() + 1);
            calls.get() == 1
        });
        assert!(result.is_err());
        assert_eq!(calls.get(), 2);
        assert_eq!(std::fs::read(path).unwrap(), bytes);
        assert_eq!(shell_version(), version);
    }

    #[test]
    fn typed_states_and_serde_defaults_remain_compatible() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("missing.json");
        assert_eq!(load_shell_cmds_typed(&missing).unwrap(), LoadState::Missing);
        let empty = directory.path().join("empty.json");
        std::fs::write(&empty, " \r\n\t").unwrap();
        assert_eq!(load_shell_cmds_typed(&empty).unwrap(), LoadState::Empty);
        append_shell_cmd(empty.to_str().unwrap(), "initialized", "echo initialized").unwrap();
        assert_eq!(load_shell_cmds(empty.to_str().unwrap()).unwrap().len(), 1);
        let legacy = directory.path().join("legacy.json");
        std::fs::write(&legacy, r#"[{"name":"old","args":"dir"}]"#).unwrap();
        let loaded = load_shell_cmds(legacy.to_str().unwrap()).unwrap();
        assert!(loaded[0].autocomplete);
        assert!(!loaded[0].keep_open);
        let saved = directory.path().join("nested").join("commands.json");
        save_shell_cmds(saved.to_str().unwrap(), &loaded).unwrap();
        assert_eq!(
            std::fs::read_to_string(saved).unwrap(),
            serde_json::to_string_pretty(&loaded).unwrap()
        );
        let malformed = directory.path().join("malformed.json");
        std::fs::write(&malformed, "{").unwrap();
        assert!(matches!(
            load_shell_cmds_typed(&malformed).unwrap_err(),
            PersistenceError::MalformedJson { .. }
        ));
        assert!(matches!(
            load_shell_cmds_typed(directory.path()).unwrap_err(),
            PersistenceError::Read { .. }
        ));
    }

    #[test]
    fn malformed_store_rejects_all_mutations_unchanged() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("commands.json");
        let invalid = b"not commands";
        std::fs::write(&path, invalid).unwrap();
        let path = path.to_str().unwrap();
        for result in [
            append_shell_cmd(path, "new", "echo new"),
            remove_shell_cmd(path, "old"),
            save_shell_cmds(path, &[command("replacement")]),
        ] {
            assert!(result.is_err());
            assert_eq!(std::fs::read(path).unwrap(), invalid);
        }
        assert!(append_shell_cmd(directory.path().to_str().unwrap(), "new", "echo").is_err());
        assert!(remove_shell_cmd(directory.path().to_str().unwrap(), "old").is_err());
        assert!(save_shell_cmds(directory.path().to_str().unwrap(), &[command("new")]).is_err());
    }

    #[test]
    fn concurrent_adds_both_survive() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = Arc::new(
            directory
                .path()
                .join("commands.json")
                .to_string_lossy()
                .into_owned(),
        );
        let barrier = Arc::new(Barrier::new(3));
        let handles = ["first", "second"].map(|name| {
            let path = Arc::clone(&path);
            let barrier = Arc::clone(&barrier);
            std::thread::spawn(move || {
                barrier.wait();
                append_shell_cmd(&path, name, &format!("echo {name}")).unwrap();
            })
        });
        barrier.wait();
        for handle in handles {
            handle.join().unwrap();
        }
        let commands = load_shell_cmds(&path).unwrap();
        assert!(commands.contains(&command("first")));
        assert!(commands.contains(&command("second")));
    }

    #[test]
    fn failed_save_retains_bytes_and_version() {
        let _guard = TEST_MUTEX.lock().unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("commands.json");
        let original = vec![command("saved")];
        std::fs::write(&path, serde_json::to_vec_pretty(&original).unwrap()).unwrap();
        let version = shell_version();
        let result = update_shell_cmds_with_save(
            path.to_str().unwrap(),
            |commands| {
                commands.push(command("lost"));
                Ok(true)
            },
            |_path, _commands| anyhow::bail!("deterministic save failure"),
        );
        assert!(result.is_err());
        assert_eq!(load_shell_cmds(path.to_str().unwrap()).unwrap(), original);
        assert_eq!(shell_version(), version);
    }
}
