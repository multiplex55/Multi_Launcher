# Folder Size

G10 owns `folder-size`. The `folder_size` plugin matches `foldersize` and emits a payload-free typed action. A File Search directory result can stage its path through Analyze folder size and bring Folder Size forward. Both routes leave the tool idle until explicit Scan. `src/gui/folder_size_dialog.rs` owns the current host and projection. `src/folder_size/session.rs` owns generation-fenced scan, refresh queue, cancellation and activity. The existing scan, model and treemap modules supply the measurements and visualization data.

| Criterion | Source-backed behavior |
| --- | --- |
| FOLDER-SIZE-01 | Open with the remembered dock/popout presentation. Support the native owner-bound folder picker and the File Search directory prefill. Choose folder, Scan, Refresh and Cancel preserve exact current root and generation. Include subfolders starts on and changes the next scan request. |
| FOLDER-SIZE-02 | Count logical bytes by file name, including separate hard-link names, and preserve empty, skipped, partial, inaccessible and terminal states. Cancellation freezes the verified partial subtotal. Show scan progress and details while the shared worker stays off the UI thread. |
| FOLDER-SIZE-03 | Keep Name, Type, Logical size, Share and Status projections, default size-descending order, and All/Files/Folders filtering. Zero total has no share. Table, Treemap and Both share row identity and selection. Sort, filter, layout and view changes reuse the current results. |
| FOLDER-SIZE-04 | Directory drill, Open in Folder Size and Up operate within the accepted projection. Copy Path and Reveal in Explorer use the correct current physical target. The row context menu owns its exact selected item and revalidates actions. |
| FOLDER-SIZE-05 | Dock and Pop Out retain current results, selection, and in-flight or queued work. Preserve native geometry and independent hidden-root completion. Close requests cancellation and retires the host. Late scan events and stale menu actions cannot publish into a replacement session. |

Use `folder_size_dialog_open_does_not_scan_and_retained_choose_starts_only_on_scan`, `file_search_folder_size_retained_prefill_focuses_without_scanning`, `folder_size_actual_prefill_held_scan_refresh_cancel_survives_host_moves`, `folder_size_treemap_links_selection_drill_and_view_modes`, and the affected cancellation or logical-byte tests. A Windows fixture can search for one directory with a 3-byte file and a nested 5-byte file, open Folder Size through the actual result action and verify an idle prefill followed by an explicit 8-byte scan. Native result-menu delivery depends on pointer or an equivalent verified route. This is a source record with GPUI and native verification pending.

## GPUI scan pane

Enter `foldersize`, choose a directory and select Scan. Include subfolders defaults on and applies to the next request. Refresh uses the displayed directory and scope. Cancel stops the current generation and the pane reports its progress or terminal summary from the shared session. Table, Treemap and Both share selection and directory navigation without restarting the scan. Dock and Pop Out preserve that state and use the remembered presentation. Analyze folder size from a current File Search directory stages that exact path. A matching root retains the report. The toolbar and inline row or tile menu provide checked Copy Path and Reveal in Explorer. Matched Windows replay and pointer-anchored menu placement remain open. [Report evidence](../CHECKPOINTS.md#g10-folder-size-table-and-treemap) · [Report actions](../CHECKPOINTS.md#g10-checked-folder-size-report-actions)

The matched Windows run verified idle folder choice, recursive and nonrecursive results, Both, drill and Up, and native rehosting of a completed scan. GPUI still needs the stock internal floating presentation, side-by-side Both view, pointer-anchored row menu, and scoped native verification of File Search prefill, active cancellation/rehost and external effects. [Matched views](../evidence/visual/folder-size/README.md)

## Floating workspace replay

The attached Folder Size tool now uses the shared floating workspace and opens in front of File Search. Both presents the table and treemap side by side at sufficient width and stacks them at compact widths. Native Dock stages the retained session before constructing the attached report, avoiding a Windows main-thread stack overflow observed in two intermediate candidates. The corrected native candidate preserved the 5-byte report and both outputs across Pop Out and Dock with File Search still open. [Validation](../VALIDATION_LOG.md#g10-p201-folder-size-floating-report) · [Visual evidence](../evidence/visual/folder-size/README.md)

Pending acceptance includes clean root exit after Dock, active-scan Cancel/rehost, pointer-anchored report actions and isolated checks of Copy and Explorer.

The fixed-height virtual table passed Windows Tab and Alt+F4 after a completed Both report was docked. [Keyboard validation](../VALIDATION_LOG.md#report-keyboard-dispatch-isolation)

The row and tile actions now open in a pointer-anchored overlay. Escape dismissal was verified in attached and native presentations. Active cancellation and external effects still need isolated native evidence. [Matched captures](../evidence/visual/folder-size/README.md#pointer-anchored-report-menu)

The ordinary toolbar now groups scan controls, checked effects and Include subfolders on one wrapping row. Windows replay verified separate active scans across Pop Out and Dock, then cancellation in both destination hosts. Checked Copy and Explorer remain open. [Validation](../VALIDATION_LOG.md#g10-p201-folder-size-active-scan-rehosting)

The Windows replay verified Reveal in Explorer from the anchored row menu after Dock. Explorer selected exactly the synthetic 5-byte file. Native Copy remains pending an isolated clipboard. [Validation](../VALIDATION_LOG.md#g10-p201-folder-size-checked-explorer-reveal)

The Scan, Refresh and Cancel controls now have matched staged, completed and active Windows behavior. GPUI retains the canonical queued refresh and frozen subtotal. Fresh native dimensions and the separate stock cancellation banner remain open. [Paired evidence](../evidence/visual/folder-size/README.md#paired-scan-refresh-and-cancel)

### Scan details

The current publication supplies expandable, bounded scan issue details and entry/issue counts. Path-bearing issues use the stock path and message, while pathless issues show the kind. Retired publications cannot supply details. Native and visual verification remains pending. [Validation](../VALIDATION_LOG.md#folder-size-scan-details-and-mkmacro-window-state)

The paired SizeProof replay retained the report, sort, filter and subfolder preference across close and direct reopen. Refresh returned 25 bytes at the top level. [B01 replay](../VALIDATION_LOG.md#b01-pad-controls-and-file-review)
