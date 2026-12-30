# Table Utility and CSV Viewer

G16 owns `table-utility`. Exact `table` and `csv` emit `table:open` and `csv:open`, selecting distinct supported profiles in the same retained dialog. `TableUtilitySession` and `multi_launcher_table_core` own bounded parsing, projection and operation authority. The dialog owns the selected profile, applied presentation and the current editor/selection.

| Criterion | Source-backed behavior |
| --- | --- |
| TABLE-UTIL-01 | Preserve Table auto delimiter, lenient rows and numeric policy. CSV uses strict CSV/TSV, header and lexical policy. Preserve typed UTF-8 source, explicit Paste/Open and Parse/Refresh, delimiter and row-width options and bounded limits. Opening and closing have no implicit clipboard effect. |
| TABLE-UTIL-02 | Render the current sorted/filtered virtual table with stable row and column selection, diagnostic and status feedback. Large file reading is bounded and read-only, with current result pages and status. Projection and selection actions carry current source/view identity. |
| TABLE-UTIL-03 | Copy current selection as supported CSV/TSV. JSON conversion/export requires matching current shape/header/projection. Preserve explicit previous valid output eligibility. Save JSON uses the current owner, exact reviewed payload and Replace JSON file? decision. Cancel leaves destination unchanged. Changed target requires current review. Opened input stays protected from replacement. |
| TABLE-UTIL-04 | Preserve remembered Dock/Pop Out and geometry, exact owner/pass, and lifetime/source/view/selection/export receipts. Close retires queued effects while keeping the in-process held draft/result according to the existing policy. |

Select `csv_command_is_typed_and_reserved_routes_fail_closed`, `table_dialog_open_and_close_do_not_read_clipboard_implicitly`, `csv_workflow_opens_sorts_filters_selects_and_copies_the_current_profile`, `table_dialog_overwrite_buttons_revalidate_the_captured_export`, `table_session_draft_edits_revoke_queued_export_receipts` and `table_utility_moves_the_same_held_file_page_and_selection_between_hosts`. `G16-EGUI-CSV-DATES` verifies the stock strict CSV launcher, explicit parse, current filter and exact output-selection count.

The canonical session accepts a frontend-neutral wake callback. The worker retains its initial callback across close and reopen, publishes before notifying, and lets the same session owner drain progress and completion through `poll()`. GPUI Search opens distinct Table and CSV profiles in one retained attached view. Paired Windows verified explicit parsing, diagnostic feedback, filtering, sort order, row/column selection and retained profile switching. Compact geometry and broader native and visual acceptance remain open. [Wake verification](../VALIDATION_LOG.md#p301-p302-table-session-worker-wake) · [Paired captures](../evidence/visual/table-utility/README.md#paired-windows-typed-workflow)

Small and large file opening use guarded picker and parse receipts. File-backed navigation retains actual page boundaries. Save JSON binds the reviewed export and requires explicit overwrite confirmation. Both frontends share the stock atomic writer and source protection. Stale intents retire on changed basis or mount. The stock writer retains a filesystem race limitation between validation and publication. [File and publication checks](../VALIDATION_LOG.md#table-files-and-mkmacro-visual-actions) cover automated behavior. Native file picker and publication acceptance remain pending.

### Clipboard actions

Explicit Paste Text updates the source. Copy Selected supports CSV, TSV and JSON with header and JSON shape controls. Copy Previous Valid CSV retains its explicit prior-basis eligibility. Completion rechecks mount, basis and restart admission. Automatic JSON fallback reports its reason. Native clipboard and file effects remain pending. [Validation](../VALIDATION_LOG.md#table-utility-clipboard-and-mkmacro-virtual-desktops)

Scoped Jump checks Basis, mount, source and page with stale geometry and held-repeat retirement. Native Jump keyboard acceptance remains pending. [Verification](../VALIDATION_LOG.md#clipboard-history-and-table-utility-jump)

Pop Out and Dock retain session state through checked utility hosting. [Automated verification](../VALIDATION_LOG.md#table-utility-docking-and-gesture-token-exchange)

## Dock and Source caret

Windows verified that Dock retires the exact popup and retains unparsed text. GPUI selects Source for immediate post-Dock typing, while stock's immediate keystroke did not change Search or Source in the replay. GPUI keeps the caret through ordinary inline echo and applies genuine text replacement. UI Automation focus readback remains open. [Evidence](../VALIDATION_LOG.md#g16-table-dock-and-caret-baseline)
