//! Profile-bound Todo snapshots and checked writes.
mod link_note;

use super::*;
use serde_json::value::RawValue;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::MutexGuard;

#[derive(Clone, Debug)]
pub struct CheckedTodoSnapshot {
    pub entries: Arc<[TodoEntry]>,
    pub generation: u64,
    pub status: Option<String>,
    pub actionable: bool,
    source: Option<Arc<Vec<u8>>>,
    writable: Arc<[bool]>,
}

struct UniqueRawObject(BTreeMap<String, Box<serde_json::value::RawValue>>);
impl<'de> serde::Deserialize<'de> for UniqueRawObject {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Visitor;
        impl<'de> serde::de::Visitor<'de> for Visitor {
            type Value = UniqueRawObject;
            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a Todo object without duplicate keys")
            }
            fn visit_map<M: serde::de::MapAccess<'de>>(
                self,
                mut map: M,
            ) -> Result<Self::Value, M::Error> {
                let mut entries = BTreeMap::new();
                while let Some((key, value)) =
                    map.next_entry::<String, Box<serde_json::value::RawValue>>()?
                {
                    if entries.insert(key, value).is_some() {
                        return Err(serde::de::Error::custom("duplicate Todo key"));
                    }
                }
                Ok(UniqueRawObject(entries))
            }
        }
        deserializer.deserialize_map(Visitor)
    }
}

fn row_writable(raw: &serde_json::value::RawValue) -> bool {
    let text = raw.get().trim_start();
    if text.starts_with('{') {
        serde_json::from_str::<UniqueRawObject>(text).is_ok()
    } else if text.starts_with('[') {
        serde_json::from_str::<Vec<Box<serde_json::value::RawValue>>>(text)
            .is_ok_and(|values| values.len() >= 3)
    } else {
        false
    }
}

fn writable_rows(bytes: &[u8]) -> anyhow::Result<Arc<[bool]>> {
    if bytes.iter().all(u8::is_ascii_whitespace) {
        return Ok(Arc::from([]));
    }
    let rows: Vec<Box<serde_json::value::RawValue>> = serde_json::from_slice(bytes)?;
    Ok(Arc::from(
        rows.iter().map(|row| row_writable(row)).collect::<Vec<_>>(),
    ))
}

#[derive(Clone, Debug)]
pub struct CheckedTodoReceipt {
    snapshot: Arc<CheckedTodoSnapshot>,
    index: usize,
    entry: TodoEntry,
    action: Action,
}

/// The complete entry observed when an editor opens. This basis belongs to the
/// issuing owner and can survive unrelated writes or reordering.
#[derive(Clone)]
pub struct CheckedTodoEditBasis {
    owner: Arc<()>,
    entry: TodoEntry,
    raw: Box<RawValue>,
}

impl CheckedTodoEditBasis {
    pub fn entry(&self) -> &TodoEntry {
        &self.entry
    }
}

pub struct CheckedTodoEdit {
    pub text: String,
    pub priority: u8,
    pub tags: String,
}

#[derive(Clone)]
pub enum CheckedTodoListEdit {
    Priority(u8),
    Tags(String),
}

/// Exact values supplied by a typed Search command. Tags retain their order,
/// duplicates and embedded punctuation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckedTodoSearchEdit {
    Priority(u8),
    Tags(Vec<String>),
}

fn parse_tags(tags: &str) -> Vec<String> {
    tags.split(',').map(str::trim).filter(|tag| !tag.is_empty()).map(str::to_owned).collect()
}

fn unique_edit_index(entries: &[TodoEntry], id: &str) -> Option<usize> {
    if id.trim().is_empty() {
        return None;
    }
    let mut matches = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.id == id);
    let (index, _) = matches.next()?;
    matches.next().is_none().then_some(index)
}

fn add_text_note_refs(entry: &mut TodoEntry) {
    for slug in entry
        .text
        .split_whitespace()
        .filter_map(|token| token.strip_prefix("@note:"))
    {
        let slug = slug.trim();
        if !slug.is_empty()
            && !entry
                .entity_refs
                .iter()
                .any(|reference| reference.kind == EntityKind::Note && reference.id == slug)
        {
            entry.entity_refs.push(EntityRef::new(
                EntityKind::Note,
                slug,
                Some(slug.to_owned()),
            ));
        }
    }
}

fn append_raw_refs(
    raw: Option<&RawValue>,
    additions: &[EntityRef],
) -> anyhow::Result<Box<RawValue>> {
    let mut references: Vec<Box<RawValue>> =
        raw.map_or_else(|| Ok(Vec::new()), |raw| serde_json::from_str(raw.get()))?;
    for reference in additions {
        references.push(serde_json::value::to_raw_value(reference)?);
    }
    Ok(serde_json::value::to_raw_value(&references)?)
}

fn patch_edit_row(
    raw: &RawValue,
    before: &TodoEntry,
    after: &TodoEntry,
) -> anyhow::Result<Box<RawValue>> {
    use serde_json::value::to_raw_value;

    let additions = &after.entity_refs[before.entity_refs.len()..];
    if raw.get().starts_with('{') {
        let mut fields = serde_json::from_str::<UniqueRawObject>(raw.get())?.0;
        if before.text != after.text {
            fields.insert("text".into(), to_raw_value(&after.text)?);
        }
        if before.priority != after.priority {
            fields.insert("priority".into(), to_raw_value(&after.priority)?);
        }
        if before.tags != after.tags {
            fields.insert("tags".into(), to_raw_value(&after.tags)?);
        }
        if !additions.is_empty() {
            let refs = append_raw_refs(fields.get("entity_refs").map(Box::as_ref), additions)?;
            fields.insert("entity_refs".into(), refs);
        }
        return Ok(to_raw_value(&fields)?);
    }

    let mut fields: Vec<Box<RawValue>> = serde_json::from_str(raw.get())?;
    anyhow::ensure!(fields.len() >= 3, "Todo row is missing required fields");
    if before.text != after.text {
        fields[1] = to_raw_value(&after.text)?;
    }
    if fields.len() == 3
        && (before.priority != after.priority || before.tags != after.tags || !additions.is_empty())
    {
        fields.push(to_raw_value(&after.priority)?);
    } else if before.priority != after.priority {
        fields[3] = to_raw_value(&after.priority)?;
    }
    if fields.len() == 4 && (before.tags != after.tags || !additions.is_empty()) {
        fields.push(to_raw_value(&after.tags)?);
    } else if before.tags != after.tags {
        fields[4] = to_raw_value(&after.tags)?;
    }
    if !additions.is_empty() {
        let refs = append_raw_refs(fields.get(5).map(Box::as_ref), additions)?;
        if fields.len() == 5 {
            fields.push(refs);
        } else {
            fields[5] = refs;
        }
    }
    Ok(to_raw_value(&fields)?)
}

pub struct CheckedTodoOwner {
    path: PathBuf,
    edit_identity: Arc<()>,
    active: AtomicBool,
    seen_loaded: AtomicBool,
    state: RwLock<Arc<CheckedTodoSnapshot>>,
    watcher: Mutex<Option<JsonWatcher>>,
    callback_gate: Mutex<()>,
    operation_gate: Mutex<()>,
    mutation_admission: Mutex<()>,
    mutations: AtomicUsize,
    wake: Arc<dyn Fn() + Send + Sync>,
}

struct MutationGuard<'a>(&'a AtomicUsize);

impl Drop for MutationGuard<'_> {
    fn drop(&mut self) { self.0.fetch_sub(1, Ordering::AcqRel); }
}

impl CheckedTodoOwner {
    fn begin_mutation(&self) -> MutationGuard<'_> {
        let _admission = self.mutation_admission.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        self.mutations.fetch_add(1, Ordering::AcqRel);
        MutationGuard(&self.mutations)
    }

    pub fn mutation_pending(&self) -> bool { self.mutations.load(Ordering::Acquire) != 0 }

    /// Hold admission while revoking provider authority. Existing mutations
    /// make the transition unavailable. Shared consumers may resume afterward.
    pub fn reserve_membership_change(&self) -> Option<MutexGuard<'_, ()>> {
        let admission = self.mutation_admission.try_lock().ok()?;
        (!self.mutation_pending()).then_some(admission)
    }
    /// Start off the UI thread. This never invokes the legacy lazy migrator.
    pub fn start(
        root: &crate::platform::app_data::AppDataRoot,
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> anyhow::Result<Arc<Self>> {
        let path = root.path().join(TODO_FILE);
        let owner = Arc::new(Self {
            path: path.clone(),
            edit_identity: Arc::new(()),
            active: AtomicBool::new(true),
            seen_loaded: AtomicBool::new(false),
            state: RwLock::new(Arc::new(CheckedTodoSnapshot {
                entries: Arc::from([]),
                generation: 0,
                status: None,
                actionable: false,
                source: None,
                writable: Arc::from([]),
            })),
            watcher: Mutex::new(None),
            callback_gate: Mutex::new(()),
            operation_gate: Mutex::new(()),
            mutation_admission: Mutex::new(()),
            mutations: AtomicUsize::new(0),
            wake,
        });
        let weak = Arc::downgrade(&owner);
        let watcher = watch_json(&path, move || {
            if let Some(owner) = weak.upgrade() {
                let Ok(_gate) = owner.callback_gate.lock() else {
                    return;
                };
                if owner.active.load(Ordering::Acquire) {
                    // `watch_json` already holds the repair read permit here.
                    owner.refresh_inner(None);
                }
            }
        })?;
        *owner
            .watcher
            .lock()
            .map_err(|_| anyhow::anyhow!("Todo watcher unavailable"))? = Some(watcher);
        owner.refresh();
        Ok(owner)
    }

    pub fn snapshot(&self) -> Arc<CheckedTodoSnapshot> {
        self.state
            .read()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Prove the live snapshot still matches the complete durable Todo source.
    /// Call this off the UI thread when revalidating a published row.
    pub fn durable_snapshot_current(
        &self,
        snapshot: &Arc<CheckedTodoSnapshot>,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<bool> {
        let valid = || self.active.load(Ordering::Acquire)
            && snapshot.actionable
            && Arc::ptr_eq(&self.snapshot(), snapshot)
            && current();
        if !valid() {
            return Ok(false);
        }
        let _permit = crate::common::repair_watch::require_path_read(&self.path)?;
        let _transaction = todo_transaction_guard();
        Ok(valid()
            && self.read_source()?.as_ref() == snapshot.source.as_deref()
            && valid())
    }

    fn read_source(&self) -> anyhow::Result<Option<Vec<u8>>> {
        match std::fs::read(&self.path) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    fn refresh(&self) {
        let permit = crate::common::repair_watch::require_path_read(&self.path);
        let error = permit.as_ref().err().map(ToString::to_string);
        self.refresh_inner(error);
    }

    fn refresh_inner(&self, permit_error: Option<String>) {
        let _transaction = todo_transaction_guard();
        let result = (|| -> anyhow::Result<Option<(Vec<u8>, Vec<TodoEntry>, Arc<[bool]>)>> {
            if let Some(error) = &permit_error {
                anyhow::bail!(error.clone());
            }
            let Some(bytes) = self.read_source()? else {
                return Ok(None);
            };
            let entries = if bytes.iter().all(u8::is_ascii_whitespace) {
                Vec::new()
            } else {
                serde_json::from_slice(&bytes)?
            };
            let writable = writable_rows(&bytes)?;
            Ok(Some((bytes, entries, writable)))
        })();
        if !self.active.load(Ordering::Acquire) {
            return;
        }
        let mut state = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let prior = state.clone();
        let (entries, source, status, actionable, writable): (
            Arc<[TodoEntry]>,
            Option<Arc<Vec<u8>>>,
            Option<String>,
            bool,
            Arc<[bool]>,
        ) = match result {
            Ok(Some((bytes, entries, writable))) => {
                self.seen_loaded.store(true, Ordering::Release);
                (
                    Arc::from(entries),
                    Some(Arc::new(bytes)),
                    None,
                    true,
                    writable,
                )
            }
            Ok(None) if !self.seen_loaded.load(Ordering::Acquire) => {
                (Arc::from([]), None, None, true, Arc::from([]))
            }
            Ok(None) => (
                prior.entries.clone(),
                prior.source.clone(),
                Some("Todo file was removed; retaining the last valid list.".into()),
                false,
                prior.writable.clone(),
            ),
            Err(error) => (
                prior.entries.clone(),
                prior.source.clone(),
                Some(format!("Could not read Todo list: {error}")),
                false,
                prior.writable.clone(),
            ),
        };
        if prior.entries == entries
            && prior.source == source
            && prior.status == status
            && prior.actionable == actionable
        {
            return;
        }
        *state = Arc::new(CheckedTodoSnapshot {
            entries,
            generation: prior.generation.wrapping_add(1).max(1),
            status,
            actionable,
            source,
            writable,
        });
        drop(state);
        (self.wake)();
    }

    pub fn receipt(
        &self,
        snapshot: &Arc<CheckedTodoSnapshot>,
        action: &Action,
    ) -> Option<CheckedTodoReceipt> {
        if !self.active.load(Ordering::Acquire)
            || !snapshot.actionable
            || !Arc::ptr_eq(&self.snapshot(), snapshot)
        {
            return None;
        }
        let index = action
            .action
            .strip_prefix("todo:done:")?
            .parse::<usize>()
            .ok()?;
        let entry = snapshot.entries.get(index)?.clone();
        if !snapshot.writable.get(index).copied().unwrap_or(false) {
            return None;
        }
        if entry.id.trim().is_empty()
            || snapshot
                .entries
                .iter()
                .filter(|row| row.id == entry.id)
                .take(2)
                .count()
                != 1
        {
            return None;
        }
        let expected = Action {
            label: format!("{} {}", if entry.done { "[x]" } else { "[ ]" }, entry.text),
            desc: "Todo".into(),
            action: format!("todo:done:{index}"),
            args: None,
        };
        if *action != expected {
            return None;
        }
        Some(CheckedTodoReceipt {
            snapshot: snapshot.clone(),
            index,
            entry,
            action: action.clone(),
        })
    }

    /// Bind an editor to the exact current row without accepting a fuzzy match or index.
    pub fn edit_basis(
        &self,
        snapshot: &Arc<CheckedTodoSnapshot>,
        id: &str,
    ) -> Option<CheckedTodoEditBasis> {
        if !self.active.load(Ordering::Acquire)
            || !snapshot.actionable
            || !Arc::ptr_eq(&self.snapshot(), snapshot)
        {
            return None;
        }
        let index = unique_edit_index(&snapshot.entries, id)?;
        if !snapshot.writable.get(index).copied().unwrap_or(false) {
            return None;
        }
        let mut rows: Vec<Box<RawValue>> =
            serde_json::from_slice(snapshot.source.as_deref()?).ok()?;
        if index >= rows.len() {
            return None;
        }
        let raw = rows.swap_remove(index);
        Some(CheckedTodoEditBasis {
            owner: self.edit_identity.clone(),
            entry: snapshot.entries[index].clone(),
            raw,
        })
    }

    /// Save the stock editor fields if the complete target record still matches.
    /// The durable write remains successful if the caller loses authority just
    /// after rename. In that case the watcher will publish the new file.
    pub fn edit(
        &self,
        basis: &CheckedTodoEditBasis,
        edit: &CheckedTodoEdit,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<Arc<CheckedTodoSnapshot>> {
        self.edit_row(basis, current, |entry| {
            entry.text.clone_from(&edit.text);
            entry.priority = edit.priority;
            entry.tags = parse_tags(&edit.tags);
            add_text_note_refs(entry);
        })
    }

    /// Change exactly the field edited in the inline Todos list.
    pub fn edit_list_field(
        &self,
        basis: &CheckedTodoEditBasis,
        edit: &CheckedTodoListEdit,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<Arc<CheckedTodoSnapshot>> {
        self.edit_row(basis, current, |entry| match edit {
            CheckedTodoListEdit::Priority(priority) => entry.priority = *priority,
            CheckedTodoListEdit::Tags(tags) => entry.tags = parse_tags(tags),
        })
    }

    /// Apply a typed Search edit only to the exact row in the published list.
    pub fn edit_indexed_checked(
        &self,
        snapshot: &Arc<CheckedTodoSnapshot>,
        index: usize,
        preimage: &TodoEntry,
        edit: &CheckedTodoSearchEdit,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<Arc<CheckedTodoSnapshot>> {
        anyhow::ensure!(
            snapshot.entries.get(index) == Some(preimage),
            "Todo selection changed"
        );
        let basis = self
            .edit_basis(snapshot, &preimage.id)
            .ok_or_else(|| anyhow::anyhow!("Todo entry is missing, ambiguous or read-only"))?;
        anyhow::ensure!(
            unique_edit_index(&snapshot.entries, &preimage.id) == Some(index),
            "Todo selection changed"
        );
        self.edit_row_with_snapshot(&basis, Some((snapshot, index)), current, |entry| match edit {
            CheckedTodoSearchEdit::Priority(priority) => entry.priority = *priority,
            CheckedTodoSearchEdit::Tags(tags) => entry.tags.clone_from(tags),
        })
    }

    fn edit_row(
        &self,
        basis: &CheckedTodoEditBasis,
        current: impl Fn() -> bool,
        mutate: impl FnOnce(&mut TodoEntry),
    ) -> anyhow::Result<Arc<CheckedTodoSnapshot>> {
        self.edit_row_with_snapshot(basis, None, current, mutate)
    }

    fn edit_row_with_snapshot(
        &self,
        basis: &CheckedTodoEditBasis,
        snapshot: Option<(&Arc<CheckedTodoSnapshot>, usize)>,
        current: impl Fn() -> bool,
        mutate: impl FnOnce(&mut TodoEntry),
    ) -> anyhow::Result<Arc<CheckedTodoSnapshot>> {
        let _mutation = self.begin_mutation();
        let _operation = self
            .operation_gate
            .lock()
            .map_err(|_| anyhow::anyhow!("Todo operation unavailable"))?;
        let _permit = crate::common::repair_watch::require_path_read(&self.path)?;
        let _transaction = todo_transaction_guard();
        let valid = || {
            self.active.load(Ordering::Acquire)
                && current()
                && snapshot.is_none_or(|(snapshot, _)| {
                    snapshot.actionable && Arc::ptr_eq(&self.snapshot(), snapshot)
                })
        };
        anyhow::ensure!(
            Arc::ptr_eq(&self.edit_identity, &basis.owner) && valid(),
            "Todo editor is no longer current"
        );

        let source = self
            .read_source()?
            .ok_or_else(|| anyhow::anyhow!("Todo file is missing"))?;
        anyhow::ensure!(
            snapshot.is_none_or(|(snapshot, _)| Some(&source) == snapshot.source.as_deref()),
            "Todo file changed; choose the current result again."
        );
        let mut entries: Vec<TodoEntry> = serde_json::from_slice(&source)?;
        let index = unique_edit_index(&entries, &basis.entry.id)
            .ok_or_else(|| anyhow::anyhow!("Todo entry is missing or ambiguous"))?;
        anyhow::ensure!(
            snapshot.is_none_or(|(_, expected)| index == expected),
            "Todo selection moved; choose the current result again."
        );
        let mut raw: Vec<Box<RawValue>> = serde_json::from_slice(&source)?;
        let actual = &raw[index];
        anyhow::ensure!(
            entries[index] == basis.entry && actual.get() == basis.raw.get(),
            "Todo entry changed; reopen it before saving"
        );

        let entry = &mut entries[index];
        mutate(entry);
        let unchanged = *entry == basis.entry;
        let bytes = if unchanged {
            source
        } else {
            raw[index] = patch_edit_row(actual, &basis.entry, entry)?;
            let bytes = serde_json::to_vec_pretty(&raw)?;
            crate::common::atomic_file::save_atomic_if(&self.path, &bytes, || {
                valid() && self.read_source().ok().flatten().as_ref() == Some(&source)
            })?;
            bytes
        };

        let writable = raw.iter().map(|row| row_writable(row)).collect::<Vec<_>>();
        let publish = valid() && self.read_source().ok().flatten().as_ref() == Some(&bytes);
        anyhow::ensure!(
            !unchanged || publish,
            "Todo editor or source changed before settlement"
        );
        let mut state = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.actionable && state.source.as_deref() == Some(&bytes) {
            return Ok(state.clone());
        }
        let next = Arc::new(CheckedTodoSnapshot {
            entries: Arc::from(entries),
            generation: state.generation.wrapping_add(1).max(1),
            status: None,
            actionable: true,
            source: Some(Arc::new(bytes)),
            writable: Arc::from(writable),
        });
        if publish {
            *state = next.clone();
        }
        drop(state);
        if publish && self.active.load(Ordering::Acquire) {
            (self.wake)();
        }
        Ok(next)
    }

    /// Append once under the current admission, keeping existing raw rows intact.
    pub fn append(
        &self,
        text: String,
        tags: &str,
        priority: u8,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        self.append_inner(None, text, parse_tags(tags), priority, Vec::new(), current)
    }

    /// Append the exact typed Search payload against the reviewed snapshot.
    pub fn append_checked(
        &self,
        snapshot: &Arc<CheckedTodoSnapshot>,
        payload: &TodoAddActionPayload,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        self.append_inner(Some(snapshot), payload.text.clone(), payload.tags.clone(),
            payload.priority, payload.refs.clone(), current)
    }

    fn append_inner(
        &self,
        snapshot: Option<&Arc<CheckedTodoSnapshot>>,
        text: String,
        tags: Vec<String>,
        priority: u8,
        refs: Vec<EntityRef>,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<()> {
        let _mutation = self.begin_mutation();
        let _operation = self.operation_gate.lock()
            .map_err(|_| anyhow::anyhow!("Todo operation unavailable"))?;
        let _permit = crate::common::repair_watch::require_path_read(&self.path)?;
        let _transaction = todo_transaction_guard();
        let valid = || self.active.load(Ordering::Acquire) && current()
            && snapshot.is_none_or(|snapshot| snapshot.actionable && Arc::ptr_eq(&self.snapshot(), snapshot));
        anyhow::ensure!(valid(), "Todo creation is no longer current");
        anyhow::ensure!(!text.trim().is_empty(), "New Todo cannot be blank");
        let source = self.read_source()?;
        anyhow::ensure!(snapshot.is_none_or(|snapshot| source.as_ref() == snapshot.source.as_deref()),
            "Todo file changed; choose the current result again.");
        let mut raw: Vec<Box<RawValue>> = match source.as_deref() {
            Some(bytes) if !bytes.iter().all(u8::is_ascii_whitespace) => serde_json::from_slice(bytes)?,
            _ => Vec::new(),
        };
        // Validate the existing list without reserializing its rows or opaque fields.
        let mut entries: Vec<TodoEntry> = raw.iter()
            .map(|row| serde_json::from_str(row.get()))
            .collect::<Result<_, _>>()?;
        let entry = new_todo_entry(text, priority, tags, refs);
        raw.push(RawValue::from_string(serde_json::to_string(&entry)?)?);
        entries.push(entry);
        let bytes = serde_json::to_vec_pretty(&raw)?;
        let writable = raw.iter().map(|row| row_writable(row)).collect::<Vec<_>>();
        crate::common::atomic_file::save_atomic_if(&self.path, &bytes, || {
            valid() && self.read_source().is_ok_and(|actual| actual == source)
        })?;
        let publish = valid() && self.read_source().is_ok_and(|actual| actual.as_ref() == Some(&bytes));
        self.settle_list_rows(entries, writable, bytes, publish);
        Ok(())
    }

    /// Remove only the uniquely identified row from the exact painted list.
    pub fn remove_checked(
        &self,
        snapshot: &Arc<CheckedTodoSnapshot>,
        id: &str,
        preimage: &TodoEntry,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<Arc<CheckedTodoSnapshot>> {
        self.remove_list_rows(snapshot, current, |entries| {
            let index = unique_edit_index(entries, id)
                .ok_or_else(|| anyhow::anyhow!("Todo entry is missing or ambiguous"))?;
            anyhow::ensure!(
                &entries[index] == preimage,
                "Todo entry changed; refresh the list"
            );
            Ok(HashSet::from([index]))
        })
    }

    /// Clear exactly the reviewed completed rows from the full unfiltered list.
    pub fn clear_completed_checked(
        &self,
        snapshot: &Arc<CheckedTodoSnapshot>,
        reviewed: &[TodoEntry],
        current: impl Fn() -> bool,
    ) -> anyhow::Result<Arc<CheckedTodoSnapshot>> {
        self.remove_list_rows(snapshot, current, |entries| {
            anyhow::ensure!(
                entries.iter().filter(|entry| entry.done).eq(reviewed),
                "Completed Todos changed; review them again"
            );
            Ok(entries.iter().enumerate()
                .filter_map(|(index, entry)| entry.done.then_some(index))
                .collect())
        })
    }

    fn remove_list_rows(
        &self,
        snapshot: &Arc<CheckedTodoSnapshot>,
        current: impl Fn() -> bool,
        select: impl FnOnce(&[TodoEntry]) -> anyhow::Result<HashSet<usize>>,
    ) -> anyhow::Result<Arc<CheckedTodoSnapshot>> {
        let _mutation = self.begin_mutation();
        let _operation = self.operation_gate.lock()
            .map_err(|_| anyhow::anyhow!("Todo operation unavailable"))?;
        let _permit = crate::common::repair_watch::require_path_read(&self.path)?;
        let _transaction = todo_transaction_guard();
        let valid = || self.active.load(Ordering::Acquire) && current()
            && snapshot.actionable && Arc::ptr_eq(&self.snapshot(), snapshot);
        anyhow::ensure!(valid(), "Todo selection is no longer current");
        let source = self.read_source()?;
        anyhow::ensure!(
            source.as_ref() == snapshot.source.as_deref(),
            "Todo file changed; refresh the list"
        );
        let removed = select(&snapshot.entries)?;
        if removed.is_empty() {
            anyhow::ensure!(valid(), "Todo selection is no longer current");
            return Ok(snapshot.clone());
        }

        let mut counts = HashMap::new();
        for entry in snapshot.entries.iter() {
            *counts.entry(entry.id.as_str()).or_insert(0usize) += 1;
        }
        anyhow::ensure!(
            removed.iter().all(|&index| {
                let entry = &snapshot.entries[index];
                !entry.id.trim().is_empty()
                    && counts.get(entry.id.as_str()) == Some(&1)
                    && snapshot.writable.get(index) == Some(&true)
            }),
            "A selected Todo is ambiguous or read-only"
        );
        let source = source.ok_or_else(|| anyhow::anyhow!("Todo file is missing"))?;
        let raw: Vec<Box<RawValue>> = serde_json::from_slice(&source)?;
        let retained_raw: Vec<_> = raw.into_iter().enumerate()
            .filter_map(|(index, row)| (!removed.contains(&index)).then_some(row))
            .collect();
        let entries = snapshot.entries.iter().enumerate()
            .filter_map(|(index, entry)| (!removed.contains(&index)).then(|| entry.clone()))
            .collect();
        let writable = retained_raw.iter().map(|row| row_writable(row)).collect();
        let bytes = serde_json::to_vec_pretty(&retained_raw)?;
        crate::common::atomic_file::save_atomic_if(&self.path, &bytes, || {
            valid() && self.read_source().is_ok_and(|actual| actual.as_ref() == Some(&source))
        })?;
        let publish = valid() && self.read_source().is_ok_and(|actual| actual.as_ref() == Some(&bytes));
        Ok(self.settle_list_rows(entries, writable, bytes, publish))
    }

    fn settle_list_rows(
        &self,
        entries: Vec<TodoEntry>,
        writable: Vec<bool>,
        bytes: Vec<u8>,
        publish: bool,
    ) -> Arc<CheckedTodoSnapshot> {
        let mut state = self.state.write().unwrap_or_else(std::sync::PoisonError::into_inner);
        if state.actionable && state.source.as_deref() == Some(&bytes) {
            return state.clone();
        }
        let next = Arc::new(CheckedTodoSnapshot {
            entries: Arc::from(entries),
            generation: state.generation.wrapping_add(1).max(1),
            status: None,
            actionable: true,
            source: Some(Arc::new(bytes)),
            writable: Arc::from(writable),
        });
        if publish {
            self.seen_loaded.store(true, Ordering::Release);
            *state = next.clone();
        }
        drop(state);
        if publish && self.active.load(Ordering::Acquire) {
            (self.wake)();
        }
        next
    }

    /// Reread the exact source and recheck the selected preimage at the durable rename boundary.
    pub fn toggle(
        &self,
        receipt: &CheckedTodoReceipt,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<Arc<CheckedTodoSnapshot>> {
        let _mutation = self.begin_mutation();
        let _operation = self
            .operation_gate
            .lock()
            .map_err(|_| anyhow::anyhow!("Todo operation unavailable"))?;
        let _permit = crate::common::repair_watch::require_path_read(&self.path)?;
        let _transaction = todo_transaction_guard();
        let valid = || {
            self.active.load(Ordering::Acquire)
                && current()
                && Arc::ptr_eq(&self.snapshot(), &receipt.snapshot)
        };
        anyhow::ensure!(
            valid() && self.receipt(&receipt.snapshot, &receipt.action).is_some(),
            "Todo selection is no longer current"
        );
        let source = self
            .read_source()?
            .ok_or_else(|| anyhow::anyhow!("Todo file is missing"))?;
        anyhow::ensure!(
            receipt.snapshot.source.as_deref() == Some(&source),
            "Todo file changed; refresh the list"
        );
        let mut entries: Vec<TodoEntry> = serde_json::from_slice(&source)?;
        anyhow::ensure!(
            entries.get(receipt.index) == Some(&receipt.entry),
            "Todo entry changed; refresh the list"
        );
        let mut raw: Vec<Box<serde_json::value::RawValue>> = serde_json::from_slice(&source)?;
        entries[receipt.index].done = !entries[receipt.index].done;
        let done = entries[receipt.index].done.to_string();
        let text = raw[receipt.index].get().trim_start();
        let updated = if text.starts_with('{') {
            let mut row = serde_json::from_str::<UniqueRawObject>(text)?.0;
            row.insert(
                "done".into(),
                serde_json::value::RawValue::from_string(done)?,
            );
            serde_json::to_string(&row)?
        } else {
            let mut row: Vec<Box<serde_json::value::RawValue>> = serde_json::from_str(text)?;
            anyhow::ensure!(row.len() >= 3, "Todo row is missing its completion field");
            row[2] = serde_json::value::RawValue::from_string(done)?;
            serde_json::to_string(&row)?
        };
        raw[receipt.index] = serde_json::value::RawValue::from_string(updated)?;
        let bytes = serde_json::to_vec_pretty(&raw)?;
        crate::common::atomic_file::save_atomic_if(&self.path, &bytes, || {
            valid() && self.read_source().ok().flatten().as_ref() == Some(&source)
        })?;
        let mut state = self
            .state
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let next = Arc::new(CheckedTodoSnapshot {
            entries: Arc::from(entries),
            generation: state.generation.wrapping_add(1).max(1),
            status: None,
            actionable: true,
            source: Some(Arc::new(bytes)),
            writable: receipt.snapshot.writable.clone(),
        });
        *state = next.clone();
        drop(state);
        if self.active.load(Ordering::Acquire) {
            (self.wake)();
        }
        Ok(next)
    }

    /// Retire the watcher and wait for any callback already in progress.
    pub fn shutdown(&self) {
        self.active.store(false, Ordering::Release);
        let _operation = self
            .operation_gate
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let watcher = self
            .watcher
            .lock()
            .ok()
            .and_then(|mut watcher| watcher.take());
        drop(watcher);
        drop(
            self.callback_gate
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn membership_reservation_serializes_mutation_admission() {
        use std::sync::{Barrier, atomic::AtomicU64};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        std::fs::write(&path, "[]").unwrap();
        let owner = Arc::new(fixture(path.clone()));
        let admitted = owner.begin_mutation();
        assert!(owner.reserve_membership_change().is_none());
        drop(admitted);

        let reservation = owner.reserve_membership_change().unwrap();
        assert!(owner.mutation_admission.try_lock().is_err());
        let epoch = Arc::new(AtomicU64::new(0));
        let barrier = Arc::new(Barrier::new(2));
        let worker = {
            let owner = owner.clone();
            let epoch = epoch.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                barrier.wait();
                owner.append("Revoked".into(), "", 1, || epoch.load(Ordering::Acquire) == 0)
            })
        };
        barrier.wait();
        epoch.fetch_add(1, Ordering::AcqRel);
        drop(reservation);
        assert!(worker.join().unwrap().is_err());
        assert!(!owner.mutation_pending());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "[]");
        // Shared Notes/Dashboard consumers retain access after the transition.
        owner.append("Shared".into(), "", 1, || true).unwrap();
        assert!(!owner.mutation_pending());
    }

    #[test]
    fn mutation_admission_is_busy_until_all_guards_settle() {
        let dir = tempfile::tempdir().unwrap();
        let owner = fixture(dir.path().join(TODO_FILE));
        assert!(!owner.mutation_pending());
        let first = owner.begin_mutation();
        let second = owner.begin_mutation();
        assert!(owner.mutation_pending());
        drop(first);
        assert!(owner.mutation_pending());
        drop(second);
        assert!(!owner.mutation_pending());
        assert!(owner.append("Task".into(), "", 1, || false).is_err());
        assert!(!owner.mutation_pending());
    }

    #[test]
    fn checked_todo_durable_snapshot_refuses_unpublished_changes_and_revoked_reads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        let first = r#"[{"id":"work","text":"Review @note:cedar","done":false,"opaque":1}]"#;
        std::fs::write(&path, first).unwrap();
        let owner = fixture(path.clone());
        owner.refresh();
        let snapshot = owner.snapshot();
        assert!(owner.durable_snapshot_current(&snapshot, || true).unwrap());

        let checks = std::cell::Cell::new(0);
        assert!(!owner.durable_snapshot_current(&snapshot, || {
            let checked = checks.get();
            checks.set(checked + 1);
            checked < 2
        }).unwrap());
        assert_eq!(checks.get(), 3);

        std::fs::write(&path, first.replace(r#""opaque":1"#, r#""opaque":2"#)).unwrap();
        assert!(Arc::ptr_eq(&snapshot, &owner.snapshot()));
        assert!(!owner.durable_snapshot_current(&snapshot, || true).unwrap());
        owner.refresh();
        assert!(owner.durable_snapshot_current(&owner.snapshot(), || true).unwrap());
    }

    fn fixture(path: PathBuf) -> CheckedTodoOwner {
        CheckedTodoOwner {
            path,
            edit_identity: Arc::new(()),
            active: AtomicBool::new(true),
            seen_loaded: AtomicBool::new(false),
            state: RwLock::new(Arc::new(CheckedTodoSnapshot {
                entries: Arc::from([]),
                generation: 0,
                status: None,
                actionable: false,
                source: None,
                writable: Arc::from([]),
            })),
            watcher: Mutex::new(None),
            callback_gate: Mutex::new(()),
            operation_gate: Mutex::new(()),
            mutation_admission: Mutex::new(()),
            mutations: AtomicUsize::new(0),
            wake: Arc::new(|| {}),
        }
    }

    #[test]
    fn checked_search_edits_preserve_exact_tags_and_unrelated_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        let sibling = r#"{"id":"b","text":"Sibling","done":true,"extra":[1, 2]}"#;
        let target = r#"{"id":"a","text":"Task","done":true,"priority":2,"tags":["old"],"opaque":{"keep":1}}"#;
        std::fs::write(&path, format!("[{target},{sibling}]")).unwrap();
        let owner = fixture(path.clone());
        owner.refresh();
        let snapshot = owner.snapshot();
        let tags = vec!["a,b".into(), "One".into(), "One".into(), "".into()];
        let next = owner.edit_indexed_checked(
            &snapshot, 0, &snapshot.entries[0], &CheckedTodoSearchEdit::Tags(tags.clone()), || true
        ).unwrap();
        assert_eq!(next.entries[0].tags, tags);
        assert!(next.entries[0].done);
        assert_eq!(next.entries[0].priority, 2);
        let rows: Vec<Box<RawValue>> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(rows[1].get(), sibling);
        let fields = serde_json::from_str::<UniqueRawObject>(rows[0].get()).unwrap().0;
        assert_eq!(fields["opaque"].get(), r#"{"keep":1}"#);
        assert!(owner.edit_indexed_checked(
            &snapshot, 0, &snapshot.entries[0], &CheckedTodoSearchEdit::Priority(9), || true
        ).is_err());
        let updated = owner.edit_indexed_checked(
            &next, 0, &next.entries[0], &CheckedTodoSearchEdit::Priority(255), || true
        ).unwrap();
        assert_eq!(updated.entries[0].priority, 255);
        assert_eq!(updated.entries[0].tags, tags);
        let cleared = owner.edit_indexed_checked(
            &updated, 0, &updated.entries[0], &CheckedTodoSearchEdit::Tags(vec![]), || true
        ).unwrap();
        assert!(cleared.entries[0].tags.is_empty());
    }

    #[test]
    fn checked_search_edits_reject_changed_source_selection_and_authority() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        let source = r#"[{"id":"a","text":"Task","done":false},{"id":"b","text":"Other","done":false}]"#;
        std::fs::write(&path, source).unwrap();
        let owner = fixture(path.clone());
        owner.refresh();
        let snapshot = owner.snapshot();
        let edit = CheckedTodoSearchEdit::Priority(3);
        assert!(owner.edit_indexed_checked(&snapshot, 1, &snapshot.entries[0], &edit, || true).is_err());
        assert!(owner.edit_indexed_checked(&snapshot, 0, &snapshot.entries[0], &edit, || false).is_err());
        let checks = std::cell::Cell::new(0);
        assert!(owner.edit_indexed_checked(&snapshot, 0, &snapshot.entries[0], &edit, || {
            let count = checks.get();
            checks.set(count + 1);
            count == 0
        }).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), source);

        let reordered = r#"[{"id":"b","text":"Other","done":false},{"id":"a","text":"Task","done":false}]"#;
        std::fs::write(&path, reordered).unwrap();
        assert!(owner.edit_indexed_checked(&snapshot, 0, &snapshot.entries[0], &edit, || true).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), reordered);
        owner.refresh();
        assert!(owner.edit_indexed_checked(&snapshot, 0, &snapshot.entries[0], &edit, || true).is_err());
        std::fs::write(&path, r#"[{"id":"a","text":"Task","done":false},{"id":"a","text":"Other","done":false}]"#).unwrap();
        owner.refresh();
        let duplicates = owner.snapshot();
        assert!(owner.edit_indexed_checked(&duplicates, 0, &duplicates.entries[0], &edit, || true).is_err());
        std::fs::write(&path, r#"[{"text":"Task","done":false}]"#).unwrap();
        owner.refresh();
        let missing_id = owner.snapshot();
        assert!(owner.edit_indexed_checked(&missing_id, 0, &missing_id.entries[0], &edit, || true).is_err());
    }

    #[test]
    fn checked_edit_accepts_reorder_and_preserves_raw_fields_and_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        let target = r#"{"id":"a","text":"Old","done":true,"priority":1,"tags":["old"],"opaque":{"keep":1},"entity_refs":[{"kind":"note","id":"keep","title":"Saved title","extra":[1, 2]}]}"#;
        let sibling = r#"["b","New sibling",false,5,["other"],[]]"#;
        std::fs::write(
            &path,
            format!(r#"[{target},{{"id":"b","text":"Sibling","done":false}}]"#),
        )
        .unwrap();
        let owner = fixture(path.clone());
        owner.refresh();
        let basis = owner.edit_basis(&owner.snapshot(), "a").unwrap();
        std::fs::write(&path, format!("[{sibling},{target}]")).unwrap();
        owner.refresh();
        let next = owner
            .edit(
                &basis,
                &CheckedTodoEdit {
                    text: "Café @note:keep @note:new @note:new @note:".into(),
                    priority: 255,
                    tags: " one,, two , one ".into(),
                },
                || true,
            )
            .unwrap();
        let entry = &next.entries[1];
        assert_eq!(entry.id, "a");
        assert!(entry.done);
        assert_eq!(entry.priority, 255);
        assert_eq!(entry.tags, ["one", "two", "one"]);
        assert_eq!(
            entry
                .entity_refs
                .iter()
                .map(|reference| reference.id.as_str())
                .collect::<Vec<_>>(),
            ["keep", "new"]
        );
        let raw: Vec<Box<RawValue>> =
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw[0].get(), sibling);
        let fields = serde_json::from_str::<UniqueRawObject>(raw[1].get())
            .unwrap()
            .0;
        assert_eq!(fields["opaque"].get(), r#"{"keep":1}"#);
        let references: Vec<Box<RawValue>> =
            serde_json::from_str(fields["entity_refs"].get()).unwrap();
        assert_eq!(
            references[0].get(),
            r#"{"kind":"note","id":"keep","title":"Saved title","extra":[1, 2]}"#
        );
    }

    #[test]
    fn checked_edit_preserves_positional_encoding_and_exact_noop() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        let original = br#"[ ["id", "Old", true] ]"#;
        std::fs::write(&path, original).unwrap();
        let owner = fixture(path.clone());
        owner.refresh();
        let snapshot = owner.snapshot();
        let basis = owner.edit_basis(&snapshot, "id").unwrap();
        let unchanged = owner
            .edit(
                &basis,
                &CheckedTodoEdit {
                    text: "Old".into(),
                    priority: 0,
                    tags: " , ".into(),
                },
                || true,
            )
            .unwrap();
        assert!(Arc::ptr_eq(&snapshot, &unchanged));
        assert_eq!(std::fs::read(&path).unwrap(), original);
        owner
            .edit(
                &basis,
                &CheckedTodoEdit {
                    text: "New @note:slug".into(),
                    priority: 42,
                    tags: "tag".into(),
                },
                || true,
            )
            .unwrap();
        let raw: Vec<Box<RawValue>> =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(
            raw[0].get(),
            r#"["id","New @note:slug",true,42,["tag"],[{"kind":"note","id":"slug","title":"slug"}]]"#
        );
    }

    #[test]
    fn checked_edit_rejects_missing_ambiguous_malformed_foreign_and_changed_raw_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        let original = br#"[{"id":"id","text":"Old","done":false,"opaque":1}]"#;
        std::fs::write(&path, original).unwrap();
        let owner = fixture(path.clone());
        owner.refresh();
        let snapshot = owner.snapshot();
        let basis = owner.edit_basis(&snapshot, "id").unwrap();
        assert!(owner.edit_basis(&snapshot, " ").is_none());
        let edit = CheckedTodoEdit {
            text: "New".into(),
            priority: 9,
            tags: String::new(),
        };
        let foreign = fixture(path.clone());
        assert!(foreign.edit(&basis, &edit, || true).is_err());
        for (changed, can_reopen) in [
            (br#"[]"#.as_slice(), false),
            (br#"[{"id":"id","text":"Old","done":false,"opaque":2}]"#, true),
            (br#"[{"id":"id","text":"Old","done":false,"opaque":1},{"id":"id","text":"Other","done":false}]"#, false),
            (br#"[{"id":"id","text":"Old","done":false,"opaque":1,"opaque":1}]"#, false),
            (br#"{incorrect json}"#, false),
        ] {
            std::fs::write(&path, changed).unwrap();
            owner.refresh();
            assert_eq!(owner.edit_basis(&owner.snapshot(), "id").is_some(), can_reopen);
            assert!(owner.edit(&basis, &edit, || true).is_err());
            assert_eq!(std::fs::read(&path).unwrap(), changed);
        }
    }

    #[test]
    fn checked_edit_rechecks_authority_and_latest_bytes_at_rename() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        let original = br#"[{"id":"id","text":"Old","done":false}]"#;
        std::fs::write(&path, original).unwrap();
        let owner = fixture(path.clone());
        owner.refresh();
        let basis = owner.edit_basis(&owner.snapshot(), "id").unwrap();
        let edit = CheckedTodoEdit {
            text: "New".into(),
            priority: 0,
            tags: String::new(),
        };
        let calls = std::cell::Cell::new(0);
        assert!(
            owner
                .edit(&basis, &edit, || {
                    calls.set(calls.get() + 1);
                    calls.get() == 1
                })
                .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), original);

        let changed = br#"[{"id":"id","text":"Old","done":false},{"id":"sibling","text":"Other","done":false}]"#;
        calls.set(0);
        assert!(
            owner
                .edit(&basis, &edit, || {
                    calls.set(calls.get() + 1);
                    if calls.get() == 2 {
                        std::fs::write(&path, changed).unwrap();
                    }
                    true
                })
                .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), changed);
    }

    #[test]
    fn checked_typed_add_preserves_refs_and_rejects_stale_or_revoked_source() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        let original = br#"[{"id":"a","text":"Existing","done":false,"opaque":{"keep":7}}]"#;
        std::fs::write(&path, original).unwrap();
        let owner = fixture(path.clone());
        owner.refresh();
        let snapshot = owner.snapshot();
        let payload = TodoAddActionPayload {
            text: "Parity Draft".into(), priority: 5, tags: vec!["demo".into()],
            refs: vec![EntityRef::new(EntityKind::Note, "note-a", None),
                EntityRef::new(EntityKind::Todo, "todo-b", None), EntityRef::new(EntityKind::Event, "event-c", None)],
        };
        assert!(owner.append_checked(&snapshot, &payload, || false).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), original);
        let changed = br#"[{"id":"external","text":"External","done":false}]"#;
        std::fs::write(&path, changed).unwrap();
        assert!(owner.append_checked(&snapshot, &payload, || true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), changed);
        std::fs::write(&path, original).unwrap();
        owner.append_checked(&snapshot, &payload, || true).unwrap();
        let next = owner.snapshot();
        let added = &next.entries[1];
        assert_eq!(added.text, payload.text);
        assert_eq!(added.priority, payload.priority);
        assert_eq!(added.tags, payload.tags);
        assert_eq!(added.entity_refs, payload.refs);
        assert!(std::fs::read_to_string(&path).unwrap().contains("\"opaque\""));
        assert!(owner.append_checked(&snapshot, &payload, || true).is_err());
        assert_eq!(owner.snapshot().entries.len(), 2);
    }

    #[test]
    fn exact_toggle_preserves_siblings_rejects_stale_and_supports_both_directions() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        std::fs::write(&path, br#"[{"id":"a","text":"Caf\u00e9","done":false,"priority":1,"tags":["work"],"opaque":{"extra":7}},{"id":"b","text":"Other","done":false}]"#).unwrap();
        let owner = fixture(path.clone());
        owner.refresh();
        let first = owner.snapshot();
        let action = project_todo_list(&first.entries, "#work").remove(0);
        assert_eq!(action.action, "todo:done:0");
        let receipt = owner.receipt(&first, &action).unwrap();
        assert!(owner.toggle(&receipt, || false).is_err());
        assert!(!owner.snapshot().entries[0].done);
        let next = owner.toggle(&receipt, || true).unwrap();
        assert!(next.entries[0].done);
        assert!(owner.toggle(&receipt, || true).is_err());
        let second = owner
            .receipt(&next, &project_todo_list(&next.entries, "#work")[0])
            .unwrap();
        assert!(!owner.toggle(&second, || true).unwrap().entries[0].done);
        let bytes = std::fs::read_to_string(path).unwrap();
        assert!(bytes.contains("\"opaque\""));
        assert!(bytes.contains("\"Other\""));
    }

    #[test]
    fn invalid_missing_and_ambiguous_ids_retain_visible_nonactionable_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        let owner = fixture(path.clone());
        owner.refresh();
        std::fs::write(&path, br#"[{"id":"same","text":"One","done":false},{"id":"same","text":"Two","done":false},{"text":"Legacy","done":false}]"#).unwrap();
        owner.refresh();
        let snapshot = owner.snapshot();
        for action in project_todo_list(&snapshot.entries, "") {
            assert!(owner.receipt(&snapshot, &action).is_none());
        }
        std::fs::write(&path, b"{bad").unwrap();
        owner.refresh();
        let invalid = owner.snapshot();
        assert_eq!(invalid.entries.len(), 3);
        assert!(!invalid.actionable);
        assert!(invalid.status.is_some());
        assert!(
            owner
                .receipt(&invalid, &project_todo_list(&invalid.entries, "")[0])
                .is_none()
        );
        std::fs::remove_file(&path).unwrap();
        owner.refresh();
        let missing = owner.snapshot();
        assert_eq!(missing.entries.len(), 3);
        assert!(!missing.actionable);
    }

    #[test]
    fn reordered_source_and_revoked_final_authority_never_toggle() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        let first =
            br#"[{"id":"a","text":"One","done":false},{"id":"b","text":"Two","done":false}]"#;
        let reordered =
            br#"[{"id":"b","text":"Two","done":false},{"id":"a","text":"One","done":false}]"#;
        std::fs::write(&path, first).unwrap();
        let owner = fixture(path.clone());
        owner.refresh();
        let snapshot = owner.snapshot();
        let receipt = owner
            .receipt(&snapshot, &project_todo_list(&snapshot.entries, "")[0])
            .unwrap();
        std::fs::write(&path, reordered).unwrap();
        assert!(owner.toggle(&receipt, || true).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), reordered);
        owner.refresh();
        let current = owner.snapshot();
        let receipt = owner
            .receipt(&current, &project_todo_list(&current.entries, "")[0])
            .unwrap();
        let calls = std::cell::Cell::new(0);
        assert!(
            owner
                .toggle(&receipt, || {
                    let count = calls.get();
                    calls.set(count + 1);
                    count == 0
                })
                .is_err()
        );
        assert_eq!(std::fs::read(&path).unwrap(), reordered);
    }

    #[test]
    fn positional_toggle_preserves_fields_and_duplicate_object_is_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        let input = br#"[["a","One",false,3,["work"],[]],{"id":"b","text":"Two","done":false,"opaque":1,"opaque":2}]"#;
        std::fs::write(&path, input).unwrap();
        let owner = fixture(path.clone());
        owner.refresh();
        let snapshot = owner.snapshot();
        let actions = project_todo_list(&snapshot.entries, "");
        let one = actions
            .iter()
            .find(|action| action.action == "todo:done:0")
            .unwrap();
        let two = actions
            .iter()
            .find(|action| action.action == "todo:done:1")
            .unwrap();
        assert!(owner.receipt(&snapshot, two).is_none());
        let receipt = owner.receipt(&snapshot, one).unwrap();
        owner.toggle(&receipt, || true).unwrap();
        let raw: Vec<Box<serde_json::value::RawValue>> =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert_eq!(raw[0].get(), r#"["a","One",true,3,["work"],[]]"#);
        assert_eq!(
            raw[1].get(),
            r#"{"id":"b","text":"Two","done":false,"opaque":1,"opaque":2}"#
        );
    }

    #[test]
    fn checked_quick_add_rechecks_admission_and_preserves_raw_siblings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        let sibling = r#"{"id":"work","text":"Work","done":true,"unknown":{"x": [1, 2]}}"#;
        let original = format!("[{sibling}]");
        std::fs::write(&path, &original).unwrap();
        let owner = fixture(path.clone());
        owner.refresh();
        let before = owner.snapshot();

        let attempts = std::cell::Cell::new(0);
        assert!(owner.append("Stale".into(), "", 0, || {
            let attempt = attempts.get();
            attempts.set(attempt + 1);
            attempt == 0
        }).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(Arc::ptr_eq(&before, &owner.snapshot()));

        owner.append(" Café launch review ".into(), "Home, Review, ", 4, || true).unwrap();
        let after = owner.snapshot();
        assert_eq!(after.generation, before.generation + 1);
        assert_eq!(after.entries.len(), 2);
        let added = &after.entries[1];
        assert!(!added.id.is_empty());
        assert_ne!(added.id, "work");
        assert_eq!(added.text, " Café launch review ");
        assert_eq!(added.priority, 4);
        assert_eq!(added.tags, ["Home", "Review"]);
        assert!(!added.done);
        let raw: Vec<Box<RawValue>> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(raw[0].get(), sibling);
        owner.refresh();
        assert!(Arc::ptr_eq(&after, &owner.snapshot()));
        owner.shutdown();
        assert!(owner.append("Retired".into(), "", 0, || true).is_err());
        assert_eq!(serde_json::from_slice::<Vec<TodoEntry>>(&std::fs::read(&path).unwrap()).unwrap().len(), 2);
    }

    #[test]
    fn checked_quick_add_deletes_only_the_reviewed_current_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        let home = r#"{"id":"home","text":"Café home","done":false,"tags":["Home"],"opaque":{"stay": [1, 2]}}"#;
        let work = r#"["work","Review work",false,3,["Work"],[]]"#;
        let completed = r#"{"id":"completed","text":"Archived","done":true,"tags":["Home"]}"#;
        let hidden = r#"["hidden","Archived",true,1,["Work"],[]]"#;
        let original = format!("[{home},{completed},{hidden},{work}]");
        std::fs::write(&path, &original).unwrap();
        let owner = fixture(path.clone());
        owner.refresh();
        let snapshot = owner.snapshot();

        assert_eq!(quick_add_filtered_indices(&snapshot.entries, "  CAFÉ "), [0]);
        assert_eq!(quick_add_filtered_indices(&snapshot.entries, "#home"), [0, 1]);
        assert_eq!(quick_add_filtered_indices(&snapshot.entries, "!#home"), [2, 3]);
        assert_eq!(quick_add_filtered_indices(&snapshot.entries, "!"), [0, 1, 2, 3]);
        assert!(owner.clear_completed_checked(&snapshot, &snapshot.entries[1..2], || true).is_err());
        assert!(owner.remove_checked(&snapshot, "work", &snapshot.entries[0], || true).is_err());
        let attempts = std::cell::Cell::new(0);
        assert!(owner.remove_checked(&snapshot, "work", &snapshot.entries[3], || {
            let attempt = attempts.get();
            attempts.set(attempt + 1);
            attempt == 0
        }).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);
        assert!(Arc::ptr_eq(&snapshot, &owner.snapshot()));

        let cleared = owner.clear_completed_checked(&snapshot, &snapshot.entries[1..3], || true).unwrap();
        assert_eq!(cleared.generation, snapshot.generation + 1);
        let read_raw = || -> Vec<Box<RawValue>> {
            serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap()
        };
        assert_eq!(read_raw().iter().map(|row| row.get()).collect::<Vec<_>>(), [home, work]);
        assert!(owner.remove_checked(&snapshot, "work", &snapshot.entries[3], || true).is_err());
        assert!(Arc::ptr_eq(&cleared, &owner.clear_completed_checked(&cleared, &[], || true).unwrap()));

        let external_home = home.replace("[1, 2]", "[3, 4]");
        std::fs::write(&path, format!("[{external_home},{work}]")).unwrap();
        assert!(owner.remove_checked(&cleared, "work", &cleared.entries[1], || true).is_err());
        owner.refresh();
        let current = owner.snapshot();
        let removed = owner.remove_checked(&current, "work", &current.entries[1], || true).unwrap();
        assert_eq!(removed.entries.len(), 1);
        assert_eq!(read_raw()[0].get(), external_home);
        owner.refresh();
        assert!(Arc::ptr_eq(&removed, &owner.snapshot()));

        let ambiguous = format!("[{completed},{completed},{external_home}]");
        std::fs::write(&path, &ambiguous).unwrap();
        owner.refresh();
        let duplicate = owner.snapshot();
        assert!(owner.remove_checked(&duplicate, "completed", &duplicate.entries[0], || true).is_err());
        assert!(owner.clear_completed_checked(&duplicate, &duplicate.entries[..2], || true).is_err());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), ambiguous);
    }

    #[test]
    fn checked_quick_add_inline_edits_change_only_the_selected_field() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(TODO_FILE);
        let target = r#"{"id":"a","text":"Keep @note:unlinked as text","done":false,"priority":2,"tags":[" padded "],"opaque":[1, 2]}"#;
        let sibling = r#"["b","Sibling",true]"#;
        std::fs::write(&path, format!("[{target},{sibling}]")).unwrap();
        let owner = fixture(path.clone());
        owner.refresh();
        let basis = owner.edit_basis(&owner.snapshot(), "a").unwrap();
        let priority = owner.edit_list_field(&basis, &CheckedTodoListEdit::Priority(4), || true).unwrap();
        assert_eq!(priority.entries[0].priority, 4);
        assert_eq!(priority.entries[0].tags, [" padded "]);
        assert!(priority.entries[0].entity_refs.is_empty());
        assert!(owner.edit_list_field(&basis, &CheckedTodoListEdit::Tags("stale".into()), || true).is_err());
        let basis = owner.edit_basis(&priority, "a").unwrap();
        let tags = owner.edit_list_field(&basis, &CheckedTodoListEdit::Tags("Home, Review, ".into()), || true).unwrap();
        assert_eq!(tags.entries[0].tags, ["Home", "Review"]);
        assert_eq!(tags.entries[0].priority, 4);
        assert_eq!(tags.entries[0].text, "Keep @note:unlinked as text");
        assert!(tags.entries[0].entity_refs.is_empty());
        let raw: Vec<Box<RawValue>> = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        assert!(raw[0].get().contains(r#""opaque":[1, 2]"#));
        assert_eq!(raw[1].get(), sibling);
    }
}
