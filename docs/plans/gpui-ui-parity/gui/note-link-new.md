# Link New Note

G12 owns `note-link-new`. In a current [Note Editor](note-editor.md) in Edit or Split, use the source context menu (Ctrl+.) → Insert link → Link new. `NoteFormNewNote` owns the retained Name draft. `NotePanel` validates exact origin and the Notes plugin resolves and publishes new targets.

| Criterion | Source-backed behavior |
| --- | --- |
| NOTE-LINK-NEW-01 | Start with a blank name and require a trimmed nonempty value. Preserve current child owner, placement and draft. Cancel or close has no content effect. |
| NOTE-LINK-NEW-02 | Validate exact note, editor, host, revision/source and Unicode selection. Resolve the first current existing target or compute the new slug and build the exact wiki link. Self-link is a no-op. Only a missing target calls the canonical note publisher. |
| NOTE-LINK-NEW-03 | Apply the prepared edit with focus/caret and undo semantics. A failed target publish retains the form and original source. Source undo does not undo a successfully created target file. |

Select `child_new_note_never_appends_for_stale_basis`, `link_new_creates_only_when_missing_and_inserts_exact_wiki_syntax`, `child_new_note_self_link_is_a_noop`, `insert_or_create_note_link_replaces_selection_and_sets_cursor` and `insert_or_create_note_link_empty_name_does_not_mutate_content` for stock coverage.

GPUI Link New has its own retained draft and geometry key on the shared Note Editor child host. The active child and captured parent editor and selection are checked before note resolution or creation. The canonical writer reserves the slug and prepares the wiki link before publication. The parent edit uses that exact slug, including when the target was written before a cache refresh warning. The GPUI Windows replay verified the blank initial form, Unicode name transfer through Pop Out and Dock, exact target creation and wiki replacement, and one Undo that leaves the target intact. Paired visual comparison and remaining cancellation cases stay open. [Focused evidence](../VALIDATION_LOG.md#p009-retained-link-new-note-form) [Native replay](../evidence/visual/note-editor/README.md#gpui-link-new-and-insert-link-native-transfers)
