//! Checked, profile-bound editor transactions for the selected GPUI owner.
use super::{GpuiGestureOwner, SERVICE};
use crate::mouse_gestures::db::{BindingEntry, BindingKind, GestureDb, GestureEntry};
use crate::mouse_gestures::engine::DirMode;
use std::io::Write;
use std::path::Path;
use std::sync::atomic::Ordering;

#[derive(Clone, Debug)]
pub struct GestureEditorSnapshot {
    pub database: GestureDb,
    pub revision: u64,
    pub enabled: bool,
    pub practice_mode: bool,
    generation: u64,
    bytes: Option<Vec<u8>>,
}

#[derive(Clone, Copy, Debug)]
pub enum QueryBindingTarget {
    Create { enabled: bool },
    CreateAndShow { enabled: bool },
    CreateAndExecute { enabled: bool },
    Edit(usize),
}

#[derive(Clone, Copy, Debug)]
pub enum ExecuteBindingTarget {
    Create { enabled: bool },
    Edit(usize),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BindingEditBasis {
    pub slot: usize,
    pub entry: BindingEntry,
}

impl BindingEditBasis {
    pub fn capture(row: &GestureEntry, slot: usize) -> Option<Self> {
        let entry = row.bindings.get(slot)?;
        let basis = Self { slot, entry: entry.clone() };
        basis.is_current(row).then_some(basis)
    }

    pub fn is_current(&self, row: &GestureEntry) -> bool {
        if row.bindings.get(self.slot) != Some(&self.entry)
            || row.bindings.iter().filter(|entry| *entry == &self.entry).take(2).count() != 1
            || !super::gpui_binding_supported(&self.entry)
            || self.entry.label.contains(['\r', '\n'])
        {
            return false;
        }
        self.entry.kind != BindingKind::Execute
            || self.entry.args.as_deref().is_none_or(|args| !args.contains(['\r', '\n']))
    }
}

#[derive(Clone, Debug)]
pub enum BindingEditPayload {
    Query { kind: BindingKind, query: String },
    Execute { target: String, args: Option<String> },
    Toggle,
}

impl BindingEditPayload {
    pub fn kind(&self) -> BindingKind {
        match self {
            Self::Query { kind, .. } => *kind,
            Self::Execute { .. } => BindingKind::Execute,
            Self::Toggle => BindingKind::ToggleLauncher,
        }
    }
}

#[derive(Clone, Debug)]
pub enum GestureEdit {
    Add,
    AddNamed { label: String },
    Delete { index: usize, expected: GestureEntry },
    DeleteBinding { index: usize, expected: GestureEntry, binding: usize },
    MoveBinding { index: usize, expected: GestureEntry, binding: usize, destination: usize },
    Rename { index: usize, expected: GestureEntry, label: String },
    DirectionMode { index: usize, expected: GestureEntry, mode: DirMode },
    Tokens { index: usize, expected: GestureEntry, tokens: String },
    Recording { index: usize, expected: GestureEntry, tokens: String, stroke: Vec<[i16; 2]> },
    ClearStroke { index: usize, expected: GestureEntry },
    SetQuery { index: usize, expected: GestureEntry, target: QueryBindingTarget, label: String, query: String },
    AddToggleLauncher { index: usize, expected: GestureEntry, label: String, enabled: bool },
    Execute { index: usize, expected: GestureEntry, binding: ExecuteBindingTarget, label: String, target: String, args: Option<String> },
    EditBinding { index: usize, expected: GestureEntry, basis: BindingEditBasis, label: String, payload: BindingEditPayload, enabled: bool },
    Enabled { index: usize, expected: GestureEntry, enabled: bool },
    BindingEnabled { index: usize, expected: GestureEntry, binding: usize, enabled: bool },
}

fn read_exact(path: &Path) -> anyhow::Result<Option<Vec<u8>>> {
    match std::fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn decode(path: &Path, bytes: Option<&[u8]>) -> anyhow::Result<GestureDb> {
    match bytes {
        None => Ok(GestureDb::default()),
        Some(bytes) if bytes.iter().all(u8::is_ascii_whitespace) => Ok(GestureDb::default()),
        Some(bytes) => crate::mouse_gestures::db::decode_gestures(path, bytes),
    }
}

fn validate_direction_tokens(db: &GestureDb, index: usize, tokens: &str) -> anyhow::Result<()> {
    let row = &db.gestures[index];
    match row.dir_mode {
        DirMode::Four => anyhow::ensure!(tokens.bytes().all(|c| matches!(c, b'U' | b'D' | b'L' | b'R')), "Use only U, D, L and R directions"),
        DirMode::Eight => anyhow::ensure!(tokens.bytes().all(|c| matches!(c, b'1'..=b'4' | b'6'..=b'9')), "Use only 1, 2, 3, 4, 6, 7, 8 and 9 directions"),
    }
    let duplicate = !tokens.is_empty() && row.enabled && db.gestures.iter().enumerate().any(
        |(i, other)| i != index && other.enabled && other.dir_mode == row.dir_mode && other.tokens == tokens,
    );
    anyhow::ensure!(!duplicate, "An enabled gesture already uses those directions");
    Ok(())
}

fn apply_edit(db: &mut GestureDb, edit: GestureEdit) -> anyhow::Result<()> {
    if matches!(edit, GestureEdit::Add | GestureEdit::AddNamed { .. }) {
        let label = match edit {
            GestureEdit::AddNamed { label } => {
                anyhow::ensure!(!label.trim().is_empty(), "Gesture name cannot be empty");
                label.trim().to_owned()
            }
            _ => format!("Gesture {}", db.gestures.len() + 1),
        };
        db.gestures.push(GestureEntry { label, tokens: String::new(), dir_mode: DirMode::Four, stroke: Vec::new(), enabled: true, bindings: Vec::new() });
        return Ok(());
    }
    let (index, expected) = match &edit {
        GestureEdit::Delete { index, expected } | GestureEdit::DeleteBinding { index, expected, .. } | GestureEdit::MoveBinding { index, expected, .. } | GestureEdit::Rename { index, expected, .. } | GestureEdit::DirectionMode { index, expected, .. } | GestureEdit::Tokens { index, expected, .. } | GestureEdit::Recording { index, expected, .. } | GestureEdit::ClearStroke { index, expected } | GestureEdit::SetQuery { index, expected, .. } | GestureEdit::AddToggleLauncher { index, expected, .. } | GestureEdit::Execute { index, expected, .. } | GestureEdit::EditBinding { index, expected, .. } | GestureEdit::Enabled { index, expected, .. } | GestureEdit::BindingEnabled { index, expected, .. } => (*index, expected.clone()),
        GestureEdit::Add | GestureEdit::AddNamed { .. } => unreachable!(),
    };
    anyhow::ensure!(db.gestures.get(index) == Some(&expected), "Gesture changed; reload before saving");
    match edit {
        GestureEdit::Delete { .. } => { db.gestures.remove(index); }
        GestureEdit::DeleteBinding { binding, .. } => {
            let bindings = &mut db.gestures[index].bindings;
            anyhow::ensure!(binding < bindings.len(), "Binding changed; reload before saving");
            bindings.remove(binding);
        }
        GestureEdit::MoveBinding { binding, destination, .. } => {
            let bindings = &mut db.gestures[index].bindings;
            anyhow::ensure!(binding < bindings.len() && destination < bindings.len()
                && binding.abs_diff(destination) == 1, "Choose an adjacent binding");
            bindings.swap(binding, destination);
        }
        GestureEdit::Rename { label, .. } => {
            anyhow::ensure!(!label.trim().is_empty(), "Gesture name cannot be empty");
            db.gestures[index].label = label;
        }
        GestureEdit::DirectionMode { mode, .. } => {
            db.gestures[index].dir_mode = mode;
        }
        GestureEdit::Tokens { tokens, .. } => {
            let tokens = tokens.trim().to_ascii_uppercase();
            validate_direction_tokens(db, index, &tokens)?;
            if db.gestures[index].tokens != tokens {
                db.gestures[index].tokens = tokens;
                db.gestures[index].stroke.clear();
            }
        }
        GestureEdit::Recording { tokens, stroke, .. } => {
            anyhow::ensure!(!tokens.is_empty() && stroke.len() >= 2, "Draw a recognizable gesture first");
            validate_direction_tokens(db, index, &tokens)?;
            crate::mouse_gestures::recorder::apply_recording(&mut db.gestures[index], &tokens, stroke);
        }
        GestureEdit::ClearStroke { .. } => db.gestures[index].stroke.clear(),
        GestureEdit::SetQuery { target, label, query, .. } => {
            anyhow::ensure!(!label.trim().is_empty(), "Binding name cannot be empty");
            anyhow::ensure!(!query.trim().is_empty() && !query.contains(['\r', '\n']), "Query must be a nonempty single line");
            let row = &mut db.gestures[index];
            let (kind, enabled) = match target {
                QueryBindingTarget::Create { enabled } => (BindingKind::SetQuery, enabled),
                QueryBindingTarget::CreateAndShow { enabled } => (BindingKind::SetQueryAndShow, enabled),
                QueryBindingTarget::CreateAndExecute { enabled } => (BindingKind::SetQueryAndExecute, enabled),
                QueryBindingTarget::Edit(binding) => {
                    anyhow::ensure!(row.bindings.get(binding).is_some_and(|entry| entry.kind.uses_query()), "Binding changed or is not an editable query binding");
                    row.bindings[binding].label = label;
                    row.bindings[binding].action = query;
                    return Ok(());
                }
            };
            row.bindings.push(BindingEntry { label, kind, action: query, args: None, enabled });
        }
        GestureEdit::AddToggleLauncher { label, enabled, .. } => {
            anyhow::ensure!(!label.trim().is_empty(), "Binding name cannot be empty");
            db.gestures[index].bindings.push(BindingEntry {
                label,
                kind: BindingKind::ToggleLauncher,
                action: String::new(),
                args: None,
                enabled,
            });
        }
        GestureEdit::Execute { binding, label, target, args, .. } => {
            anyhow::ensure!(!label.trim().is_empty(), "Binding name cannot be empty");
            let enabled = matches!(binding, ExecuteBindingTarget::Create { enabled: true });
            let candidate = BindingEntry { label, kind: BindingKind::Execute, action: target, args, enabled };
            anyhow::ensure!(super::gesture_executable(&candidate).is_some(), "Choose a supported application, shortcut, URL, document, or folder");
            let row = &mut db.gestures[index];
            if let ExecuteBindingTarget::Edit(binding) = binding {
                let existing = row.bindings.get_mut(binding).ok_or_else(|| anyhow::anyhow!("Binding changed"))?;
                anyhow::ensure!(super::gesture_executable(existing).is_some(), "Binding changed or is not a supported executable");
                existing.label = candidate.label;
                existing.action = candidate.action;
                existing.args = candidate.args;
            } else {
                row.bindings.push(candidate);
            }
        }
        GestureEdit::EditBinding { basis, label, payload, enabled, .. } => {
            anyhow::ensure!(db.gestures.iter().filter(|row| *row == &expected).take(2).count() == 1
                && basis.is_current(&db.gestures[index]), "Binding changed or is ambiguous; reload before saving");
            anyhow::ensure!(!label.trim().is_empty() && !label.contains(['\r', '\n']), "Enter a single-line binding name");
            let mut updated = basis.entry;
            let destination = payload.kind();
            let converted = destination != updated.kind;
            updated.kind = destination;
            match payload {
                BindingEditPayload::Query { kind, query } => {
                    anyhow::ensure!(kind.uses_query(), "Invalid query binding type");
                    anyhow::ensure!(!query.trim().is_empty() && !query.contains(['\r', '\n']), "Query must be a nonempty single line");
                    updated.action = query;
                    if converted { updated.args = None; }
                }
                BindingEditPayload::Execute { target, args } => {
                    anyhow::ensure!(args.as_deref().is_none_or(|args| !args.contains(['\r', '\n'])), "Arguments must use a single line");
                    updated.action = target;
                    updated.args = args;
                    anyhow::ensure!(super::gesture_executable(&updated).is_some(), "Choose a supported application, shortcut, URL, document, or folder");
                }
                BindingEditPayload::Toggle if converted => {
                    updated.action.clear();
                    updated.args = None;
                }
                BindingEditPayload::Toggle => {}
            }
            updated.label = label;
            updated.enabled = enabled;
            db.gestures[index].bindings[basis.slot] = updated;
        }
        GestureEdit::Enabled { enabled, .. } => {
            if enabled && !expected.enabled && !expected.tokens.is_empty() {
                let competing = db.gestures.iter().enumerate().any(|(other, row)| {
                    other != index && row.enabled && row.dir_mode == expected.dir_mode
                        && row.tokens == expected.tokens
                });
                anyhow::ensure!(!competing, "An enabled gesture already uses those directions");
            }
            db.gestures[index].enabled = enabled;
        }
        GestureEdit::BindingEnabled { binding, enabled, .. } => {
            let entry = db.gestures[index].bindings.get_mut(binding)
                .ok_or_else(|| anyhow::anyhow!("Binding changed; reload before saving"))?;
            anyhow::ensure!(super::gpui_binding_supported(entry), "This binding is read-only");
            entry.enabled = enabled;
        }
        GestureEdit::Add | GestureEdit::AddNamed { .. } => unreachable!(),
    }
    Ok(())
}

impl GpuiGestureOwner {
    /// Read off the UI thread; malformed or unpublished data remains read-only.
    pub fn editor_snapshot(&self) -> anyhow::Result<GestureEditorSnapshot> {
        let runtime = SERVICE.get().ok_or_else(|| anyhow::anyhow!("Mouse Gestures runtime unavailable"))?.lock().map_err(|_| anyhow::anyhow!("Mouse Gestures runtime unavailable"))?;
        anyhow::ensure!(self.active.load(Ordering::Acquire) && runtime.gpui.as_ref().is_some_and(|owner| std::ptr::eq(owner.as_ref(), self)), "Mouse Gestures owner retired");
        let _permit = crate::common::repair_watch::require_path_read(&runtime.path)?;
        let _transaction = crate::mouse_gestures::db::gestures_transaction_guard();
        let bytes = read_exact(&runtime.path)?;
        let database = decode(&runtime.path, bytes.as_deref())?;
        anyhow::ensure!(*runtime.db.lock().map_err(|_| anyhow::anyhow!("Mouse Gestures database unavailable"))? == database, "Mouse Gestures changed; wait for the watcher");
        Ok(GestureEditorSnapshot { database, revision: runtime.directory_revision, enabled: runtime.settings.enabled, practice_mode: runtime.settings.practice_mode, generation: self.editor_revision.load(Ordering::Acquire), bytes })
    }

    /// Commit the exact snapshot, then publish it through the existing runtime owner.
    pub fn commit_editor(&self, snapshot: &GestureEditorSnapshot, edit: GestureEdit, current: impl Fn() -> bool) -> anyhow::Result<GestureEditorSnapshot> {
        let mut runtime = SERVICE.get().ok_or_else(|| anyhow::anyhow!("Mouse Gestures runtime unavailable"))?.lock().map_err(|_| anyhow::anyhow!("Mouse Gestures runtime unavailable"))?;
        anyhow::ensure!(self.active.load(Ordering::Acquire) && current() && runtime.gpui.as_ref().is_some_and(|owner| std::ptr::eq(owner.as_ref(), self)) && runtime.directory_revision == snapshot.revision, "Mouse Gestures editor is no longer current");
        let _repair_permit = crate::common::repair_watch::require_path_read(&runtime.path)?;
        let transaction = crate::mouse_gestures::db::gestures_transaction_guard();
        if read_exact(&runtime.path).ok().as_ref() != Some(&snapshot.bytes) {
            self.close_admission();
            self.set_status(Some("Mouse Gestures changed or could not be read; waiting for a valid watcher publication.".into()));
            runtime.apply();
            anyhow::bail!("Mouse Gestures changed; reload before saving");
        }
        anyhow::ensure!(*runtime.db.lock().map_err(|_| anyhow::anyhow!("Mouse Gestures database unavailable"))? == snapshot.database, "Mouse Gestures changed; reload before saving");
        let mut database = snapshot.database.clone();
        apply_edit(&mut database, edit)?;
        let bytes = serde_json::to_vec_pretty(&database)?;
        let was_ready = self.ready.load(Ordering::Acquire);
        self.close_admission();
        let result = (|| -> anyhow::Result<()> {
            if snapshot.bytes.is_some() {
                crate::common::atomic_file::save_atomic_if(&runtime.path, &bytes, || read_exact(&runtime.path).ok().as_ref() == Some(&snapshot.bytes) && self.active.load(Ordering::Acquire) && current())?;
            } else {
                let parent = runtime.path.parent().ok_or_else(|| anyhow::anyhow!("Mouse Gestures directory unavailable"))?;
                let mut staged = tempfile::NamedTempFile::new_in(parent)?;
                staged.write_all(&bytes)?;
                staged.flush()?;
                staged.as_file().sync_all()?;
                anyhow::ensure!(current() && self.active.load(Ordering::Acquire), "Mouse Gestures editor is no longer current");
                staged.persist_noclobber(&runtime.path).map_err(|error| error.error)?;
            }
            Ok(())
        })();
        if let Err(error) = result {
            if was_ready && self.active.load(Ordering::Acquire) && read_exact(&runtime.path).ok().as_ref() == Some(&snapshot.bytes) {
                self.open_admission();
            } else if self.active.load(Ordering::Acquire) {
                self.set_status(Some("Mouse Gestures changed or could not be read; waiting for a valid watcher publication.".into()));
                runtime.apply();
            }
            return Err(error);
        }
        *runtime.db.lock().map_err(|_| anyhow::anyhow!("Mouse Gestures database unavailable"))? = database.clone();
        runtime.bump_directory_revision();
        if was_ready && self.active.load(Ordering::Acquire) { self.open_admission(); }
        let revision = runtime.directory_revision;
        drop(transaction);
        runtime.apply();
        (self.wake)();
        Ok(GestureEditorSnapshot { database, revision, enabled: runtime.settings.enabled, practice_mode: runtime.settings.practice_mode, generation: self.editor_revision.load(Ordering::Acquire), bytes: Some(bytes) })
    }

    pub fn editor_snapshot_is_current(&self, snapshot: &GestureEditorSnapshot) -> bool {
        self.active.load(Ordering::Acquire) && self.editor_revision.load(Ordering::Acquire) == snapshot.generation
    }
}

#[cfg(test)]
mod tests {
    use super::{apply_edit, BindingEditBasis, BindingEditPayload, ExecuteBindingTarget, GestureEdit, QueryBindingTarget};
    use crate::mouse_gestures::db::{BindingEntry, BindingKind, GestureDb};
    use crate::mouse_gestures::engine::DirMode;

    #[test]
    fn named_add_validates_before_modifying_database() {
        let mut db = GestureDb::default();
        assert!(apply_edit(&mut db, GestureEdit::AddNamed { label: "  ".into() }).is_err());
        assert!(db.gestures.is_empty());
        apply_edit(&mut db, GestureEdit::AddNamed { label: "  Circle  ".into() }).unwrap();
        assert_eq!(db.gestures[0].label, "Circle");
        assert!(db.gestures[0].bindings.is_empty());
    }

    #[test]
    fn eight_direction_bindings_create_edit_and_enable_without_changing_gesture() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        db.gestures[0].dir_mode = DirMode::Eight;
        db.gestures[0].tokens = "93".into();
        db.gestures[0].stroke = vec![[0, 0], [20, 20]];
        let original = db.gestures[0].clone();

        for target in [
            QueryBindingTarget::Create { enabled: true },
            QueryBindingTarget::CreateAndShow { enabled: false },
            QueryBindingTarget::CreateAndExecute { enabled: true },
        ] {
            let expected = db.gestures[0].clone();
            apply_edit(&mut db, GestureEdit::SetQuery {
                index: 0, expected, target, label: "Query".into(), query: "search".into(),
            }).unwrap();
        }
        let expected = db.gestures[0].clone();
        apply_edit(&mut db, GestureEdit::AddToggleLauncher {
            index: 0, expected, label: "Toggle".into(), enabled: true,
        }).unwrap();
        let expected = db.gestures[0].clone();
        apply_edit(&mut db, GestureEdit::Execute {
            index: 0, expected, binding: ExecuteBindingTarget::Create { enabled: true },
            label: "Tool".into(), target: r"C:\Tools\sample.exe".into(), args: None,
        }).unwrap();
        let expected = db.gestures[0].clone();
        let basis = BindingEditBasis::capture(&expected, 0).unwrap();
        apply_edit(&mut db, GestureEdit::EditBinding {
            index: 0, expected: expected.clone(), basis: basis.clone(),
            label: "Updated".into(),
            payload: BindingEditPayload::Query { kind: BindingKind::SetQuery, query: "updated".into() },
            enabled: false,
        }).unwrap();
        assert!(!basis.is_current(&db.gestures[0]));
        assert!(apply_edit(&mut db, GestureEdit::EditBinding {
            index: 0, expected, basis, label: "Stale".into(),
            payload: BindingEditPayload::Toggle, enabled: true,
        }).is_err());
        let expected = db.gestures[0].clone();
        apply_edit(&mut db, GestureEdit::BindingEnabled { index: 0, expected, binding: 0, enabled: true }).unwrap();
        assert!(db.gestures[0].bindings[0].enabled);
        assert_eq!(db.gestures[0].dir_mode, original.dir_mode);
        assert_eq!(db.gestures[0].tokens, original.tokens);
        assert_eq!(db.gestures[0].stroke, original.stroke);
        assert_eq!(db.gestures[0].bindings.len(), 5);
    }

    #[test]
    fn checked_direction_mode_updates_only_the_exact_row_mode() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        let row = &mut db.gestures[0];
        row.label = "Existing imported gesture".into();
        row.tokens = "LR".into();
        row.stroke = vec![[0, 0], [20, 0]];
        row.enabled = false;
        row.bindings.push(BindingEntry {
            label: "Existing action".into(),
            kind: BindingKind::ToggleLauncher,
            action: String::new(),
            args: None,
            enabled: true,
        });
        let before = db.clone();
        let change = |index| GestureEdit::DirectionMode {
            index,
            expected: before.gestures[0].clone(),
            mode: DirMode::Eight,
        };
        assert!(apply_edit(&mut db, change(1)).is_err());
        assert_eq!(db, before);
        apply_edit(&mut db, change(0)).unwrap();
        let mut expected = before.clone();
        expected.gestures[0].dir_mode = DirMode::Eight;
        assert_eq!(db, expected);
        assert!(apply_edit(&mut db, change(0)).is_err());
        assert_eq!(db, expected);
    }

    #[test]
    fn eight_way_manual_and_recorded_directions_validate_in_the_current_mode() {
        let mut db = GestureDb::default();
        for _ in 0..3 {
            apply_edit(&mut db, GestureEdit::Add).unwrap();
        }
        db.gestures[0].dir_mode = DirMode::Eight;
        db.gestures[0].stroke = vec![[0, 0], [20, 0]];
        db.gestures[1].tokens = "9".into();
        db.gestures[2].dir_mode = DirMode::Eight;
        db.gestures[2].tokens = "7".into();
        let before = db.clone();
        let tokens = |text: &str| GestureEdit::Tokens {
            index: 0,
            expected: before.gestures[0].clone(),
            tokens: text.into(),
        };
        for invalid in ["R", "5", "0", "7"] {
            assert!(apply_edit(&mut db, tokens(invalid)).is_err());
            assert_eq!(db, before);
        }
        apply_edit(&mut db, tokens(" 9 ")).unwrap();
        assert_eq!(db.gestures[0].tokens, "9");
        assert!(db.gestures[0].stroke.is_empty());

        let after_manual = db.clone();
        let stroke = vec![[0, 0], [20, 20]];
        let recording = |text: &str| GestureEdit::Recording {
            index: 0,
            expected: after_manual.gestures[0].clone(),
            tokens: text.into(),
            stroke: stroke.clone(),
        };
        for invalid in ["D", "5", "7"] {
            assert!(apply_edit(&mut db, recording(invalid)).is_err());
            assert_eq!(db, after_manual);
        }
        apply_edit(&mut db, recording("3")).unwrap();
        assert_eq!(db.gestures[0].tokens, "3");
        assert_eq!(db.gestures[0].stroke, stroke);
        assert_eq!(db.gestures[1..], before.gestures[1..]);
    }

    #[test]
    fn checked_recording_commits_tokens_and_stroke_together() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        db.gestures[1].tokens = "L".into();
        let before = db.clone();
        let recording = |tokens: &str| GestureEdit::Recording {
            index: 0,
            expected: before.gestures[0].clone(),
            tokens: tokens.into(),
            stroke: vec![[-32767, 0], [32767, 0]],
        };
        assert!(apply_edit(&mut db, recording("L")).is_err());
        assert_eq!(db, before);
        apply_edit(&mut db, recording("R")).unwrap();
        assert!(apply_edit(&mut db, recording("R")).is_err());
        assert_eq!(db.gestures[0].label, "Gesture R");
        assert_eq!(db.gestures[0].tokens, "R");
        assert_eq!(db.gestures[0].stroke, vec![[-32767, 0], [32767, 0]]);
        assert_eq!(db.gestures[1], before.gestures[1]);
        let expected = db.gestures[0].clone();
        apply_edit(&mut db, GestureEdit::ClearStroke { index: 0, expected }).unwrap();
        assert!(db.gestures[0].stroke.is_empty());
        assert_eq!(db.gestures[0].tokens, "R");
        assert_eq!(db.gestures[0].label, "Gesture R");
    }

    #[test]
    fn checked_binding_move_preserves_entries_and_rejects_stale_or_nonadjacent_moves() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        let binding = BindingEntry { label: "Find".into(), kind: BindingKind::SetQuery, action: "hash".into(), args: None, enabled: true };
        db.gestures[0].bindings = vec![
            binding.clone(),
            BindingEntry { label: "Other".into(), enabled: false, args: Some("retained".into()), ..binding.clone() },
            binding,
        ];
        let expected = db.gestures[0].clone();
        let edit = |binding, destination| GestureEdit::MoveBinding {
            index: 0, expected: expected.clone(), binding, destination,
        };
        assert!(apply_edit(&mut db, edit(0, 3)).is_err());
        assert!(apply_edit(&mut db, edit(0, 2)).is_err());
        assert!(apply_edit(&mut db, edit(0, 0)).is_err());
        assert!(apply_edit(&mut db, edit(3, 2)).is_err());
        apply_edit(&mut db, edit(1, 0)).unwrap();
        assert_eq!(db.gestures[0].bindings, vec![
            expected.bindings[1].clone(), expected.bindings[0].clone(), expected.bindings[2].clone(),
        ]);
        assert!(apply_edit(&mut db, edit(1, 0)).is_err());
    }

    #[test]
    fn checked_binding_enablement_preserves_sibling_bindings() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        let binding = BindingEntry { label: "Find".into(), kind: BindingKind::SetQuery, action: "hash".into(), args: None, enabled: true };
        db.gestures[0].bindings = vec![binding.clone(), BindingEntry { label: "Other".into(), ..binding.clone() }];
        let expected = db.gestures[0].clone();
        let edit = GestureEdit::BindingEnabled { index: 0, expected: expected.clone(), binding: 1, enabled: false };
        apply_edit(&mut db, edit.clone()).unwrap();
        assert!(apply_edit(&mut db, edit).is_err());
        assert_eq!(db.gestures[0].bindings[0], binding);
        assert_eq!(db.gestures[0].bindings[1], BindingEntry { enabled: false, ..expected.bindings[1].clone() });
    }

    #[test]
    fn checked_binding_removal_preserves_the_gesture_and_other_bindings() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        let binding = BindingEntry {
            label: "Find".into(),
            kind: BindingKind::SetQuery,
            action: "hash".into(),
            args: None,
            enabled: true,
        };
        db.gestures[0].bindings = vec![
            binding.clone(),
            BindingEntry { label: "Other".into(), enabled: false, ..binding },
        ];
        let before = db.gestures[0].clone();
        let edit = GestureEdit::DeleteBinding { index: 0, expected: before.clone(), binding: 0 };
        apply_edit(&mut db, edit.clone()).unwrap();
        assert!(apply_edit(&mut db, edit).is_err());
        let mut after = before;
        after.bindings.remove(0);
        assert_eq!(db.gestures, vec![after]);
    }

    #[test]
    fn checked_delete_rejects_stale_row_and_preserves_sibling() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        let original = db.clone();
        let edit = GestureEdit::Delete { index: 0, expected: original.gestures[0].clone() };
        db.gestures.swap(0, 1);
        assert!(apply_edit(&mut db, edit.clone()).is_err());
        assert_eq!(db.gestures, vec![original.gestures[1].clone(), original.gestures[0].clone()]);
        db.gestures.swap(0, 1);
        apply_edit(&mut db, edit).unwrap();
        assert_eq!(db.gestures, vec![original.gestures[1].clone()]);
    }

    #[cfg(windows)]
    #[test]
    fn checked_execute_edit_round_trips_and_preserves_siblings() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        db.gestures[0].tokens = "LR".into();
        db.gestures[0].stroke = vec![[1, 2]];
        db.gestures[0].bindings.push(BindingEntry { label: "query".into(), kind: BindingKind::SetQuery, action: "hello".into(), args: None, enabled: true });
        let before = db.gestures[0].clone();
        let edit = GestureEdit::Execute { index: 0, expected: before.clone(), binding: ExecuteBindingTarget::Create { enabled: true },
            label: "app".into(), target: r"C:\Tools\app.exe".into(), args: Some(r#"--name "two words""#.into()) };
        apply_edit(&mut db, edit.clone()).unwrap();
        assert!(apply_edit(&mut db, edit).is_err());
        assert_eq!(db.gestures[0].bindings[0], before.bindings[0]);
        assert_eq!(db.gestures[0].stroke, before.stroke);
        let bytes = serde_json::to_vec(&db).unwrap();
        let restored: GestureDb = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(restored, db);
        let expected = db.gestures[0].clone();
        db.gestures[0].bindings[1].enabled = false;
        let disabled = db.gestures[0].clone();
        assert!(apply_edit(&mut db, GestureEdit::Execute { index: 0, expected, binding: ExecuteBindingTarget::Edit(1), label: "new".into(), target: r"C:\Tools\other.exe".into(), args: None }).is_err());
        apply_edit(&mut db, GestureEdit::Execute { index: 0, expected: disabled, binding: ExecuteBindingTarget::Edit(1), label: "new".into(), target: r"C:\Tools\other.exe".into(), args: None }).unwrap();
        assert!(!db.gestures[0].bindings[1].enabled);
        assert_eq!(db.gestures[0].bindings[0], before.bindings[0]);
    }

    #[cfg(windows)]
    #[test]
    fn checked_execute_creation_persists_disabled_and_exact_arguments() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        let expected = db.gestures[0].clone();
        let edit = |target: &str| GestureEdit::Execute {
            index: 0, expected: expected.clone(), binding: ExecuteBindingTarget::Create { enabled: false },
            label: "Saved tool".into(), target: target.into(), args: Some(r#""different fixture.txt""#.into()),
        };
        assert!(apply_edit(&mut db, edit(r"C:\Tools\sample.lnk")).is_err());
        assert_eq!(db.gestures[0], expected);
        apply_edit(&mut db, edit(r"C:\Tools\sample.exe")).unwrap();
        assert_eq!(db.gestures[0].bindings[0], BindingEntry {
            label: "Saved tool".into(), kind: BindingKind::Execute, action: r"C:\Tools\sample.exe".into(),
            args: Some(r#""different fixture.txt""#.into()), enabled: false,
        });
    }

    #[cfg(windows)]
    #[test]
    fn checked_execute_associations_preserve_target_and_binding_state() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        let expected = db.gestures[0].clone();
        apply_edit(&mut db, GestureEdit::Execute {
            index: 0, expected, binding: ExecuteBindingTarget::Create { enabled: false },
            label: "Website".into(), target: "https://example.com/path".into(), args: None,
        }).unwrap();
        let expected = db.gestures[0].clone();
        assert!(apply_edit(&mut db, GestureEdit::Execute {
            index: 0, expected: expected.clone(), binding: ExecuteBindingTarget::Edit(0),
            label: "Website".into(), target: "https://example.com/".into(), args: Some("--invalid".into()),
        }).is_err());
        apply_edit(&mut db, GestureEdit::Execute {
            index: 0, expected, binding: ExecuteBindingTarget::Edit(0), label: "Document".into(),
            target: r"C:\Docs\report.pdf".into(), args: Some("  exact args  ".into()),
        }).unwrap();
        let binding = &db.gestures[0].bindings[0];
        assert!(!binding.enabled);
        assert_eq!(binding.action, r"C:\Docs\report.pdf");
        assert_eq!(binding.args.as_deref(), Some("  exact args  "));
    }

    #[test]
    fn checked_enabled_transition_preserves_rows_and_refuses_stale_or_ambiguous_enable() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        db.gestures[0].tokens = "LR".into();
        db.gestures[0].stroke = vec![[1, 2]];
        db.gestures[0].bindings.push(BindingEntry { label: "query".into(), kind: BindingKind::SetQuery, action: "hello".into(), args: Some("keep".into()), enabled: false });
        let original = db.gestures[0].clone();
        let mut conflicting = original.clone();
        conflicting.label = "other".into();
        db.gestures.push(conflicting.clone());
        apply_edit(&mut db, GestureEdit::Enabled { index: 0, expected: original.clone(), enabled: false }).unwrap();
        let mut disabled = original.clone();
        disabled.enabled = false;
        assert_eq!(db.gestures, vec![disabled.clone(), conflicting.clone()]);
        assert!(apply_edit(&mut db, GestureEdit::Enabled { index: 0, expected: original.clone(), enabled: true }).is_err());
        assert!(apply_edit(&mut db, GestureEdit::Enabled { index: 0, expected: disabled.clone(), enabled: true }).is_err());
        assert_eq!(db.gestures, vec![disabled.clone(), conflicting.clone()]);
        apply_edit(&mut db, GestureEdit::Enabled { index: 1, expected: conflicting.clone(), enabled: false }).unwrap();
        apply_edit(&mut db, GestureEdit::Enabled { index: 0, expected: disabled, enabled: true }).unwrap();
        assert_eq!(db.gestures[0], original);
        conflicting.enabled = false;
        assert_eq!(db.gestures[1], conflicting);

        // The legacy Eight row still has Four-mode tokens. An enabled row in
        // another mode does not conflict, and Disable always remains available.
        let mut eight = conflicting;
        eight.dir_mode = DirMode::Eight;
        db.gestures[1] = eight.clone();
        let set_eight = |expected, enabled| GestureEdit::Enabled { index: 1, expected, enabled };
        apply_edit(&mut db, set_eight(eight.clone(), true)).unwrap();
        let mut enabled_eight = eight.clone();
        enabled_eight.enabled = true;
        assert_eq!(db.gestures[1], enabled_eight);
        let mut competing_eight = enabled_eight.clone();
        competing_eight.label = "Eight-mode duplicate".into();
        db.gestures.push(competing_eight.clone());
        apply_edit(&mut db, set_eight(enabled_eight.clone(), false)).unwrap();
        assert!(apply_edit(&mut db, set_eight(enabled_eight, true)).is_err());
        assert!(apply_edit(&mut db, set_eight(eight.clone(), true)).is_err());
        assert_eq!(db.gestures, vec![original, eight, competing_eight]);
    }

    #[test]
    fn add_rename_and_supported_binding_preserve_other_records() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        let original = db.gestures[0].clone();
        assert_eq!(original.label, "Gesture 1");
        assert!(original.enabled && original.tokens.is_empty());
        db.gestures[0].bindings.push(BindingEntry { label: "other".into(), kind: BindingKind::Execute, action: "x".into(), args: None, enabled: true });
        let expected = db.gestures[0].clone();
        assert!(apply_edit(&mut db, GestureEdit::SetQuery { index: 0, expected: expected.clone(), target: QueryBindingTarget::Edit(0), label: "x".into(), query: "q".into() }).is_err());
        apply_edit(&mut db, GestureEdit::SetQuery { index: 0, expected, target: QueryBindingTarget::Create { enabled: false }, label: "query".into(), query: "hello".into() }).unwrap();
        assert_eq!(db.gestures[0].bindings[0].kind, BindingKind::Execute);
        assert_eq!(db.gestures[0].bindings[1].kind, BindingKind::SetQuery);
        assert!(!db.gestures[0].bindings[1].enabled);
        let expected = db.gestures[0].clone();
        apply_edit(&mut db, GestureEdit::SetQuery {
            index: 0,
            expected,
            target: QueryBindingTarget::CreateAndShow { enabled: true },
            label: "Show query".into(),
            query: "  show me  ".into(),
        }).unwrap();
        let binding = &db.gestures[0].bindings[2];
        assert_eq!(binding.kind, BindingKind::SetQueryAndShow);
        assert_eq!(binding.action, "  show me  ");
        assert!(binding.enabled);
        let expected = db.gestures[0].clone();
        apply_edit(&mut db, GestureEdit::AddToggleLauncher {
            index: 0,
            expected: expected.clone(),
            label: "Toggle launcher".into(),
            enabled: false,
        }).unwrap();
        assert_eq!(&db.gestures[0].bindings[..3], &expected.bindings);
        let toggle = &db.gestures[0].bindings[3];
        assert_eq!(toggle.kind, BindingKind::ToggleLauncher);
        assert!(!toggle.enabled && toggle.action.is_empty() && toggle.args.is_none());
    }

    #[test]
    fn editing_query_and_show_preserves_kind_and_enabled_state() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        db.gestures[0].bindings.push(BindingEntry {
            label: "Existing".into(),
            kind: BindingKind::SetQueryAndShow,
            action: "old query".into(),
            args: None,
            enabled: false,
        });
        let expected = db.gestures[0].clone();
        apply_edit(&mut db, GestureEdit::SetQuery {
            index: 0,
            expected,
            target: QueryBindingTarget::Edit(0),
            label: "Updated".into(),
            query: "  exact query  ".into(),
        }).unwrap();
        let binding = &db.gestures[0].bindings[0];
        assert_eq!(binding.kind, BindingKind::SetQueryAndShow);
        assert_eq!(binding.label, "Updated");
        assert_eq!(binding.action, "  exact query  ");
        assert!(!binding.enabled);
    }

    #[test]
    fn creating_and_editing_query_and_execute_preserves_exact_query_and_binding_state() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        let sibling = BindingEntry {
            label: "Keep query".into(),
            kind: BindingKind::SetQuery,
            action: "original".into(),
            args: None,
            enabled: true,
        };
        db.gestures[0].bindings.push(sibling.clone());
        let before_add = db.gestures[0].clone();
        apply_edit(&mut db, GestureEdit::SetQuery {
            index: 0,
            expected: before_add.clone(),
            target: QueryBindingTarget::CreateAndExecute { enabled: false },
            label: "Open Help".into(),
            query: "  help  ".into(),
        }).unwrap();
        let added = db.gestures[0].clone();
        assert_eq!(added.bindings[1].action, "  help  ");
        assert_eq!(added.bindings[1].kind, BindingKind::SetQueryAndExecute);
        assert!(added.bindings[1].args.is_none() && !added.bindings[1].enabled);

        let edit = |expected| GestureEdit::SetQuery {
            index: 0,
            expected,
            target: QueryBindingTarget::Edit(1),
            label: "Open Hash".into(),
            query: "  hash  ".into(),
        };
        assert!(apply_edit(&mut db, edit(before_add)).is_err());
        assert_eq!(db.gestures[0], added);
        apply_edit(&mut db, edit(added)).unwrap();
        let bindings = &db.gestures[0].bindings;
        assert_eq!(bindings[0], sibling);
        assert_eq!(bindings[1].kind, BindingKind::SetQueryAndExecute);
        assert_eq!(bindings[1].label, "Open Hash");
        assert_eq!(bindings[1].action, "  hash  ");
        assert!(!bindings[1].enabled);
    }

    #[test]
    fn checked_binding_child_edit_updates_exact_slot_and_preserves_unowned_fields() {
        for kind in [
            BindingKind::SetQuery, BindingKind::SetQueryAndShow,
            BindingKind::SetQueryAndExecute, BindingKind::ToggleLauncher,
            #[cfg(windows)]
            BindingKind::Execute,
        ] {
            let mut db = GestureDb::default();
            apply_edit(&mut db, GestureEdit::Add).unwrap();
            let sibling = BindingEntry {
                label: "Sibling".into(), kind: BindingKind::SetQuery,
                action: "sibling".into(), args: None, enabled: true,
            };
            let existing = BindingEntry {
                label: "Original".into(), kind, enabled: false,
                action: if kind == BindingKind::Execute { r"C:\Apps\sample.exe".into() } else { "old value".into() },
                args: Some("original arguments".into()),
            };
            db.gestures[0].tokens = "L".into();
            db.gestures[0].stroke = vec![[1, 2]];
            db.gestures[0].bindings = vec![sibling.clone(), existing.clone(), sibling];
            let before = db.gestures[0].clone();
            let basis = BindingEditBasis::capture(&before, 1).unwrap();
            let payload = match kind {
                BindingKind::Execute => BindingEditPayload::Execute {
                    target: r"C:\Apps\other.exe".into(), args: Some("new arguments".into()),
                },
                BindingKind::ToggleLauncher => BindingEditPayload::Toggle,
                _ => BindingEditPayload::Query { kind, query: "  exact query  ".into() },
            };
            let edit = GestureEdit::EditBinding {
                index: 0, expected: before.clone(), basis, label: "Updated".into(), payload, enabled: true,
            };
            let mut changed = db.clone();
            changed.gestures[0].bindings.swap(0, 1);
            assert!(apply_edit(&mut changed, edit.clone()).is_err());
            let mut ambiguous = db.clone();
            ambiguous.gestures.push(before.clone());
            assert!(apply_edit(&mut ambiguous, edit.clone()).is_err());
            ambiguous.gestures[0].bindings.push(existing.clone());
            assert!(BindingEditBasis::capture(&ambiguous.gestures[0], 1).is_none());

            apply_edit(&mut db, edit).unwrap();
            let updated = &db.gestures[0].bindings[1];
            assert_eq!(updated.kind, kind);
            assert_eq!(updated.label, "Updated");
            assert!(updated.enabled);
            match kind {
                BindingKind::Execute => {
                    assert_eq!(updated.action, r"C:\Apps\other.exe");
                    assert_eq!(updated.args.as_deref(), Some("new arguments"));
                }
                BindingKind::ToggleLauncher => {
                    assert_eq!(updated.action, existing.action);
                    assert_eq!(updated.args, existing.args);
                }
                _ => {
                    assert_eq!(updated.action, "  exact query  ");
                    assert_eq!(updated.args, existing.args);
                }
            }
            db.gestures[0].bindings[1] = existing;
            assert_eq!(db.gestures[0], before);
        }
    }

    #[test]
    fn checked_binding_child_converts_exact_slot_with_canonical_destination_fields() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        let original = BindingEntry {
            label: "Original".into(), kind: BindingKind::SetQueryAndShow,
            action: "original query".into(), args: Some("legacy arguments".into()), enabled: false,
        };
        let sibling = BindingEntry {
            label: "Sibling".into(), kind: BindingKind::SetQuery,
            action: "untouched".into(), args: None, enabled: true,
        };
        db.gestures[0].bindings = vec![original.clone(), sibling.clone()];
        let edit = |expected: crate::mouse_gestures::db::GestureEntry, payload| GestureEdit::EditBinding {
            index: 0, basis: BindingEditBasis::capture(&expected, 0).unwrap(),
            expected, label: "Original".into(), payload, enabled: false,
        };
        let initial = db.gestures[0].clone();
        apply_edit(&mut db, edit(initial.clone(), BindingEditPayload::Toggle)).unwrap();
        assert_eq!(db.gestures[0].bindings[0], BindingEntry {
            kind: BindingKind::ToggleLauncher, action: String::new(), args: None, ..original.clone()
        });
        assert!(apply_edit(&mut db, edit(initial, BindingEditPayload::Toggle)).is_err());

        let toggled = db.gestures[0].clone();
        apply_edit(&mut db, edit(toggled, BindingEditPayload::Query {
            kind: BindingKind::SetQueryAndExecute, query: "  exact query  ".into(),
        })).unwrap();
        assert_eq!(db.gestures[0].bindings[0], BindingEntry {
            kind: BindingKind::SetQueryAndExecute, action: "  exact query  ".into(), args: None, ..original.clone()
        });

        #[cfg(windows)]
        {
            let query = db.gestures[0].clone();
            assert!(apply_edit(&mut db, edit(query.clone(), BindingEditPayload::Execute {
                target: r"C:\Apps\sample.lnk".into(), args: Some("--unsupported".into()),
            })).is_err());
            assert_eq!(db.gestures[0], query);
            apply_edit(&mut db, edit(query, BindingEditPayload::Execute {
                target: r"C:\Apps\sample.exe".into(), args: Some(r#""fixture.txt""#.into()),
            })).unwrap();
            assert_eq!(db.gestures[0].bindings[0], BindingEntry {
                kind: BindingKind::Execute, action: r"C:\Apps\sample.exe".into(),
                args: Some(r#""fixture.txt""#.into()), ..original.clone()
            });
            let executable = db.gestures[0].clone();
            apply_edit(&mut db, edit(executable, BindingEditPayload::Query {
                kind: BindingKind::SetQueryAndShow, query: "returned query".into(),
            })).unwrap();
            assert_eq!(db.gestures[0].bindings[0], BindingEntry {
                action: "returned query".into(), args: None, ..original
            });
        }
        assert_eq!(db.gestures[0].bindings[1], sibling);
    }

    #[test]
    fn edits_preserve_unowned_binding_and_unchanged_stroke() {
        let mut db = GestureDb::default();
        apply_edit(&mut db, GestureEdit::Add).unwrap();
        db.gestures[0].tokens = "LR".into();
        db.gestures[0].stroke = vec![[1, 2]];
        db.gestures[0].bindings.push(BindingEntry { label: "old".into(), kind: BindingKind::SetQuery, action: "old".into(), args: Some("kept".into()), enabled: false });
        let row = db.gestures[0].clone();
        apply_edit(&mut db, GestureEdit::Tokens { index: 0, expected: row, tokens: "lr".into() }).unwrap();
        assert_eq!(db.gestures[0].stroke, vec![[1, 2]]);
        let row = db.gestures[0].clone();
        assert!(apply_edit(&mut db, GestureEdit::Rename { index: 0, expected: row.clone(), label: "  ".into() }).is_err());
        assert!(apply_edit(&mut db, GestureEdit::SetQuery { index: 0, expected: row.clone(), target: QueryBindingTarget::Edit(0), label: "new".into(), query: "a\nb".into() }).is_err());
        apply_edit(&mut db, GestureEdit::SetQuery { index: 0, expected: row, target: QueryBindingTarget::Edit(0), label: "new".into(), query: "value".into() }).unwrap();
        assert!(!db.gestures[0].bindings[0].enabled);
        assert_eq!(db.gestures[0].bindings[0].args.as_deref(), Some("kept"));
    }
}
