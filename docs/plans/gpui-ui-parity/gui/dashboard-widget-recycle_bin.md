# Recycle Bin Widget

G23 owns `dashboard-widget-recycle_bin`. The `RecycleBinWidget::settings_ui` callback owns this slot's configuration draft through the Dashboard Editor.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-RECYCLE-01 | Preserve read-only snapshot totals, empty/unavailable state, refresh and separate Clean confirmation. Clean calls the actual Windows cross-drive operation. Verify the completion/failure contract with a fake backend before acceptance. |

Use a synthetic totals snapshot. Select `typed_destructive_metadata_maps_all_eight_existing_protocols` and `destructive_confirmation_supports_queue_confirm_and_cancel_paths` without emptying the real bin.

Native and GPUI remain pending.

### GPUI statistics and Refresh

The widget reads shared cache statistics with per-slot refresh scheduling and exact ticket checks. Unavailable statistics remain distinct from an empty bin. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#calendar-membership-and-recycle-bin)

### GPUI checked Clean

Clean requires exact current slot confirmation and one-shot effect admission. Cancellation and stale receipts prevent dispatch. Fake effects passed focused verification. Real Windows cleanup and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#recycle-clean-and-now-playing)

## Independent Clean membership

Recycle Enabled controls direct Search authority. Dashboard Clean retains its independent exact origin and confirmation guard. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#recycle-membership-and-system-controls-power-plan)
