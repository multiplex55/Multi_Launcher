# Quick Notes

The [paired Todo menu replay](../VALIDATION_LOG.md#paired-note-editor-find-and-quick-notes-todo-replay-2026-12-19) verified Escape and row retention for short and long labels. GPUI wrapped the long label across multiple lines. Keyboard focus return and selection remain pending.

G12 owns `quick-notes`. The `notes` plugin accepts the bare `note` or `notes` query and emits `note:dialog` for the Quick Notes panel. `src/gui/notes_dialog.rs` owns the retained list, inline draft and row actions. `src/plugins/note.rs` owns source files, slugs and the shared notes cache.

| Criterion | Source-backed behavior |
| --- | --- |
| QUICK-NOTES-01 | Search note content, aliases, slugs and tags case-insensitively. Show stable, virtualized rows and bounded previews. Keep the last good derived result and defer refresh while the inline draft is active. |
| QUICK-NOTES-02 | Add Note and row Edit open the inline multiline draft. Save requires nonempty input, derives a new title from the first line, uses the existing slug on edit and retains the draft on failure. Successful saves update the shared cache and command results. The draft context can insert a timestamp at the caret. |
| QUICK-NOTES-03 | Row Open or owned row Jump Mode opens the exact [Note Editor](note-editor.md). Preserve row action ownership for Edit, Open externally, Copy link/slug, aliases, templates, link wrapping, Remove and Link to todo. Support the Unused Assets and optional Templates entry routes. |
| QUICK-NOTES-04 | Preserve remembered Dock/Pop Out and geometry, retained draft and scroll, exact row and child ownership, and stale host action rejection. Refresh remains usable across live host changes. |

Select `note_root_query_returns_actions_in_order`, `quick_notes_browsing_virtualizes_rows_and_reuses_geometry`, `quick_notes_defers_drafts_and_keeps_last_good_candidate_until_recovery`, `failed_quick_notes_edit_retains_dialog_and_committed_note`, `quick_notes_visible_host_buttons_move_the_same_draft_and_discard_stale_host_intent`, `note_open_receipt_rejects_closed_reopened_and_docked_list` and `jump_mode_notes_rows_use_visible_slug_identity_and_fresh_enter_opens_exact_note` when covering the respective boundary. `G12-EGUI-QUICK-NOTES-EDITOR` covers the actual launcher, body-text filter, multiline Add Note draft and Cancel retaining the filter and source. Row context Open, Save and host changes remain open for the matched stock replay. GPUI has focused verification for the independent movable and resizable attached Quick Notes frame, retained list and checked inline Add/Edit. Checked Quick Notes Pop Out and Dock and native-parent Note Editor Open have focused evidence. Matched Windows verification and the remaining Quick Notes criteria are open. [Quick Notes native host checkpoint](../CHECKPOINTS.md#p009-checked-native-quick-notes-and-parent-open) [Quick Notes attachment checkpoint](../CHECKPOINTS.md#p009-attached-floating-quick-notes) [Checkpoint](../CHECKPOINTS.md#p009-retained-quick-notes)

## Visual reference

[Paired Windows Quick Notes captures](../evidence/visual/quick-notes/README.md) record stock and GPUI browse and draft layouts.

## Daily-driver context-menu reconciliation

The egui Browse note header in `src/gui/notes_dialog.rs` owns Open, Edit, Open externally, Copy link, Copy slug, conditional Manage aliases and Create note from template, Meta → Wrap links in note, Remove Note, and eligible Link to todo entries in that order. The inline edit field owns Insert timestamp at the captured caret. Both anchors support Shift+F10 and Escape focus restoration. GPUI Quick Notes currently exposes standalone row actions but lacks these two owned menus. Capture equivalent disposable Browse and inline-edit states before changing the GPUI composition. Bind row actions to the exact retained note and existing checked operations. Verify keyboard invocation, stale-owner dismissal and return focus in attached and popped out hosts.

The separate full Note Editor menus in `src/gui/note_panel.rs` also require reconciliation. Its text menu is selection- and document-bound, and rendered images have their own width/reset menu. Track those separately from Quick Notes and the launcher Search result menu.

The draft now has a GPUI right-click **Insert timestamp** action. The source inventory above describes the gap at its starting checkpoint. Verify right-click selection head, Unicode, undo, Escape and host transfers against egui. Keyboard invocation and the Browse header menu are outstanding. [Compile receipt](../VALIDATION_LOG.md#p009-quick-notes-draft-timestamp-context-action)

The keyboard follow-up now routes Shift+F10 and right-click through one draft popup and guards Quick Notes pane Escape while the popup is open. Replay both entry points, keyboard choice, Escape focus return and rehost against stock. Browse header and full Note Editor menus remain open.

Browse now implements right-click **Open** and **Edit** on the exact row. See the [Windows replay](../VALIDATION_LOG.md#p009-quick-notes-browse-open-and-edit) for verified scope and remaining menu criteria.

Browse now includes **Open externally**, **Copy link**, and **Copy slug** in stock order. [Compile receipt](../VALIDATION_LOG.md#p009-quick-notes-browse-external-open-and-copy-actions)

**Remove Note** now uses the shared reviewed removal flow. [Compile receipt](../VALIDATION_LOG.md#p009-quick-notes-browse-remove-note)

**Manage aliases** and **Create note from template** follow Copy slug and precede Meta. Each follows its own Notes setting. Manage aliases opens the exact row's Note Editor through the same checked route as Open. Create note from template opens the stock `note templates` chooser in launcher Search. The popped-out path keeps Quick Notes mounted and checks its original foreground window, row, projection, and host before handing off. Paired Windows replay remains open for the attached and popped-out routes, including a foreground change while the launcher reveal is pending.

**Meta → Wrap links in note** can reach the exact retained Note Editor in its own native window. It saves the wrapped form of the editor's draft while Quick Notes retains foreground. A failed write preserves the original draft. If the editor's host closes after commit, the retained editor applies the saved text in its recovered host. Paired Windows replay remains open for a dirty draft, a no-op, and a host closing during completion. [Focused evidence](../VALIDATION_LOG.md#p009-quick-notes-wrap-links-in-a-separate-note-editor)

### Membership transition

An open or rehosting Quick Notes surface blocks a Notes membership change. Pending transitions fence new opens and retire old receipts while retaining drafts and shared note data. [Verification](../VALIDATION_LOG.md#notes-membership-and-window-list)

## Quick Notes Gesture Open

Exact bare note and notes Gesture Open retains filter and draft. Cold and warm admission are checked without write or clipboard effects. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#quick-notes-exact-gesture-open)

## Gesture reload

The note reload and notes reload routes use the existing worker and a single epoch. Audit records successful reloads. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#explicit-quick-notes-reload-gesture)
