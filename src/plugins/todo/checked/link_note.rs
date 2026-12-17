//! Checked Note links from a Todo row's context menu.
use super::{CheckedTodoEditBasis, CheckedTodoOwner, CheckedTodoSnapshot};
use crate::common::entity_ref::{EntityKind, EntityRef};
use crate::plugins::note::{self, NoteLinkMenuTarget};
use std::sync::Arc;

impl CheckedTodoOwner {
    /// Add the exact note selected from the reviewed catalog to this Todo.
    pub fn link_note(
        &self,
        basis: &CheckedTodoEditBasis,
        target: &NoteLinkMenuTarget,
        notes_version: u64,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<Arc<CheckedTodoSnapshot>> {
        let (version, catalog) = note::note_link_menu_targets_snapshot_with_version()?;
        anyhow::ensure!(
            reviewed_link_is_current(version, &catalog, notes_version, target),
            "Note selection changed or cannot be linked; reopen the menu"
        );
        self.edit_note_link(basis, target, || {
            current() && note::note_version() == notes_version
        })
    }

    fn edit_note_link(
        &self,
        basis: &CheckedTodoEditBasis,
        target: &NoteLinkMenuTarget,
        current: impl Fn() -> bool,
    ) -> anyhow::Result<Arc<CheckedTodoSnapshot>> {
        self.edit_row(basis, current, |entry| {
            let token = format!("@note:{}", target.slug);
            if !entry.text.contains(&token) {
                if !entry.text.is_empty() && !entry.text.ends_with(' ') {
                    entry.text.push(' ');
                }
                entry.text.push_str(&token);
            }
            if !entry
                .entity_refs
                .iter()
                .any(|reference| reference.kind == EntityKind::Note && reference.id == target.slug)
            {
                entry.entity_refs.push(EntityRef::new(
                    EntityKind::Note,
                    target.slug.clone(),
                    Some(target.title.clone()),
                ));
            }
        })
    }
}

fn reviewed_link_is_current(
    version: u64,
    catalog: &[NoteLinkMenuTarget],
    reviewed_version: u64,
    target: &NoteLinkMenuTarget,
) -> bool {
    if version != reviewed_version
        || target.slug.is_empty()
        || target.slug.contains('#')
        || target.slug.chars().any(char::is_whitespace)
        || target.slug.trim_matches([',', '.', ';', ')']) != target.slug
    {
        return false;
    }
    let mut matches = catalog.iter().filter(|note| note.slug == target.slug);
    matches.next() == Some(target) && matches.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::{CheckedTodoOwner, NoteLinkMenuTarget, reviewed_link_is_current};
    use crate::platform::app_data::AppDataRoot;
    use crate::plugins::todo::TODO_FILE;
    use serde_json::value::RawValue;
    use std::{cell::Cell, sync::Arc};

    fn target() -> NoteLinkMenuTarget {
        NoteLinkMenuTarget {
            slug: "review-notes".into(),
            title: "Review Notes".into(),
            alias: None,
            aliases: Vec::new(),
        }
    }

    #[test]
    fn checked_todo_note_link_requires_exact_catalog_version_and_unique_target() {
        let note = target();
        assert!(reviewed_link_is_current(
            3,
            std::slice::from_ref(&note),
            3,
            &note
        ));
        assert!(!reviewed_link_is_current(
            4,
            std::slice::from_ref(&note),
            3,
            &note
        ));
        assert!(!reviewed_link_is_current(
            3,
            &[note.clone(), note.clone()],
            3,
            &note
        ));
        let mut renamed = note.clone();
        renamed.title = "Renamed".into();
        assert!(!reviewed_link_is_current(3, &[renamed], 3, &note));
        let mut invalid = note;
        invalid.slug = "left#anchor".into();
        assert!(!reviewed_link_is_current(
            3,
            std::slice::from_ref(&invalid),
            3,
            &invalid
        ));
    }

    #[test]
    fn checked_todo_note_link_is_idempotent_and_preserves_opaque_data() {
        let dir = tempfile::tempdir().unwrap();
        let root = AppDataRoot::from_settings_path(dir.path().join("settings.json")).unwrap();
        let path = dir.path().join(TODO_FILE);
        let row = r#"["work","Review @note:unrelated ",false]"#;
        let sibling = r#"{"id":"sibling","text":"Keep","done":true,"opaque":[1, 2]}"#;
        let original = format!("[{row},{sibling}]");
        std::fs::write(&path, &original).unwrap();
        let owner = CheckedTodoOwner::start(&root, Arc::new(|| {})).unwrap();
        let basis = owner.edit_basis(&owner.snapshot(), "work").unwrap();
        let note = target();

        let calls = Cell::new(0);
        assert!(
            owner
                .edit_note_link(&basis, &note, || {
                    let call = calls.get();
                    calls.set(call + 1);
                    call == 0
                })
                .is_err()
        );
        assert_eq!(std::fs::read_to_string(&path).unwrap(), original);

        let linked = owner.edit_note_link(&basis, &note, || true).unwrap();
        let entry = &linked.entries[0];
        assert_eq!(entry.text, "Review @note:unrelated @note:review-notes");
        assert_eq!(entry.entity_refs.len(), 1);
        assert_eq!(entry.entity_refs[0].id, note.slug);
        assert_eq!(
            entry.entity_refs[0].title.as_deref(),
            Some(note.title.as_str())
        );
        let bytes = std::fs::read(&path).unwrap();
        let rows: Vec<Box<RawValue>> = serde_json::from_slice(&bytes).unwrap();
        let fields: Vec<Box<RawValue>> = serde_json::from_str(rows[0].get()).unwrap();
        assert_eq!(fields[3].get(), "0");
        assert_eq!(fields[4].get(), "[]");
        assert_eq!(rows[1].get(), sibling);

        let basis = owner.edit_basis(&linked, "work").unwrap();
        let repeated = owner.edit_note_link(&basis, &note, || true).unwrap();
        assert!(Arc::ptr_eq(&linked, &repeated));
        assert_eq!(std::fs::read(&path).unwrap(), bytes);
        owner.shutdown();
    }
}
