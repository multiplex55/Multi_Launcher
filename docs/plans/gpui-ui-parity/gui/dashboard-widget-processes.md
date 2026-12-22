# Processes Widget

G23 owns `dashboard-widget-processes`. The `ProcessesWidget::settings_ui` callback owns the selected widget configuration draft through the Dashboard Editor.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-PROCESSES-01 | Retain refresh, PID-grouped rows and row limit. Switch and Kill are explicit live process actions keyed by current PID. Keep their effects separate from refresh and validate the current target in parity checks. |

Select `cached_process_results_preserve_modes_and_filtering`, `requests_arriving_during_work_form_a_followup_batch` and `static_and_manual_widgets_are_event_driven`. Use generated process identities without invoking Kill.

Native and GPUI remain pending.

Process search uses shared runtime and checked native identity for activation. Processes picker async ownership remains open. [Verification](../VALIDATION_LOG.md#radial-cell-media-and-process-search)

Process Kill checks birth on the same native handle before termination. [Verification](../VALIDATION_LOG.md#process-kill-and-system-search)

Session volume uses the shared checked audio lane. [Verification](../VALIDATION_LOG.md#workspace-draft-and-session-volume)

## Terminal Process Switch Quick Tools checkpoint

The shared Process cache now supplies an exact fresh idle snapshot witness to the Dashboard Quick Tools rank-zero Switch admission. Complete routed candidates require known identities, with canonical PID birth revalidation and history. Ordinary Process Search retains its previous snapshot refresh behavior. Kill and cold or refreshing Quick Tools queries remain manual. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-canvas-clipboard-and-terminal-process-switch-quick-tools)

## Processes membership checkpoint

Pending and disabled Processes membership fence the current Search projection, wake and Quick Tools, with retirement at admission and settlement. Re-enabling retains the existing runtime and cannot revive the previous process birth and epoch authority. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#processes-membership-and-favorite-snippets)

## GPUI Processes projection

Stock grouping, limits and refresh modes use the shared process cache. Checked Switch requires the current slot, source and process birth identity. Settlement controls delivery. Kill is disabled pending a Dashboard-specific checked receipt. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#file-search-membership-and-dashboard-processes)

## Dashboard Process Kill

Kill binds the current slot and exact process birth to the shared checked native owner. Successful settlement records history. Focused tests use fake effects. Native termination and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diff-membership-and-dashboard-process-kill)
