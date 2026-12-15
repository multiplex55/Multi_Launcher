# Dashboard Editor

G23 owns `dashboard-editor`. The `dashboard` query offers Dashboard Settings, which opens the retained layout editor. The owner keeps the same draft across dock, popout and launcher hide.

| Criterion | Source-backed behavior |
| --- | --- |
| DASHBOARD-EDITOR-01 | Preserve dimensions, slot ordering, drag/preview, current selection, widget choice and descriptor settings. Reject stale or invalid rows and colliding placement. Preserve separate per-section presentation memory. |
| DASHBOARD-EDITOR-02 | Save validates and publishes the current authorized draft through the layout store. Failure retains the editable draft. A corrupt source remains protected. Closing without Save leaves runtime configuration intact. Preserve both scoped destructive confirmations. |

Select `dashboard_editor_detached_launcher_route_renders_hidden_and_docks_back`, `dashboard_editor_visible_host_buttons_pop_out_and_dock_the_same_draft`, `failed_coalesced_save_and_close_keeps_editor_open_and_draft_retryable` and `corrupt_document_stays_read_only_when_editor_save_is_attempted`. `G23-EGUI-DASHBOARD-QUICK-TOOLS` verifies the actual editor, selected settings callback and close without save. GPUI offers the retained docked editor through the stock Search route and Settings. Grid changes, slot placement, descriptor Add, reviewed Remove, Swap, Save and discard use the checked canonical draft. Recent Notes Properties and Reset now use the checked layout draft. Other widget-specific forms, unexpected native host loss and remaining Jump targets stay open. [Dashboard Editor checkpoint](../CHECKPOINTS.md#p102-checked-dashboard-layout-editor)

[Windows editor captures](../evidence/visual/dashboard-editor/README.md) show the stock attached layout, GPUI's retained attachment and its native editor. [Checked region placement](../evidence/visual/dashboard-editor/README.md#checked-region-placement) verifies selected-slot rectangle drawing, immediate overlap rejection, retained spans on empty-cell moves, dirty Dock, and exact Save and Discard.

## Toolbar Jump Mode

Stock registers the parent controls in `src/gui/dashboard_editor_dialog.rs` lines 1065–1247. GPUI measures the existing controls in `dashboard_editor/jump.rs` and uses the live numeric inputs in `placement_fields.rs`. With no selected slot and all toolbar actions visible, both hosts use the following order.

| Hints | Controls in order |
| --- | --- |
| A–C | Pop Out or Dock, Rows, Columns |
| D–I | Show preview, Snap to free space on edit, Show swap, Show remove, Auto-place nearest, Compact layout |
| J–P | Add slot, Reload, Save, Expand all, Collapse all, Split horizontally, Split vertically |

Hints transfer focus only. The ordinary checked listeners still own editing, saving and host transfer. The selected slot token, draft revision, grid inputs, host mount and eligible controls must still match the measured state. A child menu or modal owns input ahead of the toolbar. GPUI uses a 26 px minimum checkbox height when Jump is enabled.

[Paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-toolbar-jump-mode) covers the attached and native toolbar. Initial focus and dirty native Alt+F4 differed. The separate warning-only Auto-place free slot control is absent in GPUI. Per-slot and preview cell hints, child items and confirmation hints remain open.
