# Temporary Files Widget

G23 owns `dashboard-widget-tempfiles`. The `TempfilesWidget::settings_ui` callback owns this slot's configuration draft through the Dashboard Editor.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-TEMPFILES-01 | Preserve current ordered files, alias and path, refresh, error and empty state. Add opens the existing draft. Explicit Open and Clear use the exact row path. Clear All uses the destructive confirmation policy. |

Use an explicit scratch `ML_TMP_DIR` and a fabricated file. Select `list_returns_existing_files`, `background_loader_is_nonblocking_single_flight_and_owned` and `typed_destructive_metadata_maps_all_eight_existing_protocols`.

## Editor settings and runtime scope

The [Tempfiles Properties receipt](../VALIDATION_LOG.md#p102-dashboard-editor-tempfiles-properties) covers the ordinary Dashboard Editor settings. The file limit defaults to 8, the refresh interval to 10.0 seconds and the throttled minimum to 5.0 seconds. The same typed configuration and legacy manual flag drive the saved policy. Both editors retained 1 file, a 12.5-second interval and a 7.5-second throttled minimum through Dock and Pop Out. Both decoded saves matched the expected layout.

In the [paired tile captures](../evidence/visual/dashboard-editor/README.md#p102-dashboard-editor-tempfiles-properties), GPUI applied the saved one-file limit immediately and retained alpha after Refresh. Stock still showed alpha, beta and gamma after Refresh. On cold reopen stock showed only alpha and kept it after Refresh. Live update timing remains open. All three synthetic files retained their original hashes in each profile. Add, Open, Clear, Clear All review, errors and empty states still require separate evidence.

## Editor Jump scope

The [Tempfiles Jump record](../VALIDATION_LOG.md#p019-dashboard-editor-tempfiles-jump) covers the selected slot’s retained numeric fields and Refresh mode popup. Both editors showed A Auto, B Manual, C Throttled. A hint focuses an option and the next activation edits the Dashboard draft. The native Throttled panel exposed H for Minimum interval and ZG for Reset. Auto omitted Minimum interval and moved Reset to ZF. Both editors retained the pending 8.5-second minimum across Dock, hiding and showing the field, and Pop Out. These controls do not execute file actions or change the runtime refresh contract.
