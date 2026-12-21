# Hotkey Directory

G24 owns `hotkey-directory`. Settings → Hotkeys opens the retained directory. Its provenance snapshots represent configured and acknowledged hotkeys while each feature owns its actual registration and editor.

| Criterion | Source-backed behavior |
| --- | --- |
| HOTKEY-DIR-01 | Preserve held host/session, filter, category and stable sort, configured and current state and conflicts. Preserve selected stable owner and entry on unrelated updates. |
| HOTKEY-DIR-02 | An accepted Edit validates source publication, row revision, owner, exact unique target and current host. Route to the correct Settings, Paste Sequence, macro, radial or gesture editor without dispatching a hotkey or replacing dirty state. Keep unavailable and unsupported targets explicit. |

Select `hotkey_directory_ui_opens_from_settings_and_edits_only_after_fresh_activation`, `hotkey_directory_ui_revalidates_owner_revision_and_current_edit_target`, `hotkey_directory_accepted_source_updates_without_retargeting_selection` and `hosted_directory_native_sort_popup_keeps_owned_input_after_discard`. Native and GPUI remain pending.

GPUI source now shares filtering and sorting and retains a standalone directory with checked Main Settings launcher navigation. Other owner publications, editor destinations and hosted presentation remain pending. [Verification](../VALIDATION_LOG.md#hotkey-directory-and-specialized-settings)

Shared projection preserves egui evidence and reservations. GPUI broader publication and destination routing remain pending. [Verification](../VALIDATION_LOG.md#directory-projection-and-virtual-desktop-runtime)

GPUI now checks source publication and routes supported destinations with receipt, rehost and asynchronous loading guards. Registration evidence and authoring coverage remain incomplete for the cases recorded in the [verification](../VALIDATION_LOG.md#directory-publications-and-destinations). Docking and native acceptance remain pending.

The directory retains dock and popout lifecycle. Registration receipts and live radial document reconciliation remain open as recorded in the [verification](../VALIDATION_LOG.md#hosted-directory-and-authoring).

Directory acceptance checks exact document, action, chord, generation and live observer health. [Verification](../VALIDATION_LOG.md#live-radial-macro-and-screen-draw-receipts)
