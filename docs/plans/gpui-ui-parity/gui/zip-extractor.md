# ZIP Extractor

G10 owns `zip-extractor`. The built-in `zip_extractor` plugin matches `zip` and opens a fresh utility without archive I/O. Downloads Triage can hand off the exact selected archive snapshot and a suggested destination. `src/gui/zip_extractor_dialog.rs` owns one retained Windows host with Extract and Create modes. `src/archive` owns catalog, plan, writing, provenance and creation validation.

| Criterion | Source-backed behavior |
| --- | --- |
| ZIP-01 | The direct launcher opens Extract without a path payload. Triage loads only the exact selected archive and may suggest a vacant sibling destination. Preserve native docking and popout, remembered geometry and one session, including hidden-root polling and correct close retirement. |
| ZIP-02 | Extract can choose or reload the source, edit or choose the destination, filter catalog names, sort by archive order or name, and select all, clear or choose physical entry/subtree identities. Preserve valid same-source overrides and reject stale picker results by owner, mode and revision. |
| ZIP-03 | Preview the plan without writing. Show destination, selected physical entries, planned outputs and issues. Confirm and extract requires the current eligible `PreviewToken` and explicit acknowledgement. Source, destination or selection changes revoke stale authority. |
| ZIP-04 | Only one accepted writer uses the exact guarded plan and captured paths. Preserve Stored/Deflated support, quotas, CRC checks, collision/no-overwrite behavior, provenance warning and complete, partial, canceled and not-started outcomes. Use the existing cancel and cleanup path. |
| ZIP-05 | Create adds files or folders, chooses an output ZIP, provides bounded member rows and per-entry path Apply/Remove, and reports layout conflicts. Validate the exact current revision. Create requires a nonempty validated layout, no unapplied drafts and a chosen destination. Preserve source revalidation, atomic no-overwrite publish, progress, cancellation and cleanup. |
| ZIP-06 | Collect owner-bound pickers for the archive, extraction destination, files, folder and save path. Rehost preserves current applicable drafts, while mode/host revisions fence stale picker and write decisions. On close, request cancellation and drain retained work through the app owner. |

`G10-EGUI-ZIP-HANDOFF-PREVIEW` records native Downloads Triage handoff, read-only preview and the empty Create gate. No archive write occurred. Use `zip_extractor_command_opens_panel_without_starting_archive_io`, `extract_picker_cancel_and_stale_results_preserve_drafts`, `zip_host_preview_confirm_survives_moves_and_rejects_discarded_actions`, `session_preview_keeps_held_handles_and_has_no_effect_before_confirmation` and the scoped creation tests. GPUI, actual output operations and remaining native interaction evidence are pending.

## Matched Windows reference

Stock native picker and read-only preview showed both Deflated entries and the explicit acknowledgement gate. Create showed a staged 14-byte member with editable archive path and disabled Create ZIP. GPUI Search with the ZIP plugin enabled exposed no command. Route and retain the shared Extract session first, and then reuse CreationSession for Create. [Visual evidence](../evidence/visual/zip-extractor/README.md)

GPUI now opens a retained Extract window from exact `zip` Search and uses the shared session for real catalog and read-only preview. Native replay kept the selected entries, filter, destination and plan through Pop Out and Dock. The GPUI write action, Create and Downloads Triage handoff remain open. [Validation](../VALIDATION_LOG.md#g10-p204-gpui-zip-extract-preview)

GPUI now requires acknowledgement of the exact current preview before confirming extraction. The Windows replay verified destination-change revocation, occupied-output rejection, an acknowledged native extraction, exact output bytes and a retained completed result after Dock. Create, Triage handoff and active cancellation replay remain open. [Validation](../VALIDATION_LOG.md#g10-p204-gpui-checked-zip-extraction)

GPUI Create uses the canonical creation session in the same retained window. The native replay staged a 14-byte source, kept an unapplied path through Pop Out/Dock, verified the applied layout and published the exact renamed member. Native folder input, active Create cancellation and Downloads Triage handoff remain open. [Validation](../VALIDATION_LOG.md#g10-p204-gpui-create-zip)

Native folder input, active Create cancellation, and Extract preview retention across mode and host transitions passed using the committed Create candidate. The ZIP archive and Extract destination remained unpublished. [Validation](../VALIDATION_LOG.md#zip-native-create-cancellation-and-extract-retention)

The checked Downloads Triage handoff passed native replay for attached and existing popup delivery with retained Dock and scoped keyboard focus. Both Deflated entries are labeled accurately. Preview remained explicit and the destination stayed absent. [Replay](../VALIDATION_LOG.md#g10-and-g11-checked-downloads-triage-to-zip)
