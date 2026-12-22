# Scratchpad

G23 owns `dashboard-widget-scratchpad`. The `ScratchpadWidget::settings_ui` callback owns this slot's configuration draft through the Dashboard Editor.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-SCRATCHPAD-01 | Preserve text, refresh, timestamp insertion and explicit Copy. Scope debounced JSON writes and loads to current path, generation and content. Protect dirty text against stale loads and malformed source against replacement. |

Use an explicit fixture path. Select `jump_mode_dashboard_simple_controls_scratchpad_focus_and_discarded_input`, `stale_load_from_previous_path_cannot_overwrite_current_edit` and `missing_and_empty_initialize_but_malformed_storage_is_preserved`.

Native and GPUI remain pending.

## Retained Scratchpad and checked recovery

Scratchpad uses retained text drafts, exact storage-path and file-baseline CAS and one background file lane. IME-safe editing, caret insertion, undo, checked copy and debounced saves retain draft authority, including saves while hidden. Failed or retired drafts are recoverable through checked retry, copy and reviewed discard, with exact receipt and newer-edit protection. Dashboard Editor supports typed checked storage file, refresh mode, refresh interval, conditional throttle interval, save debounce and Reset. Focused verification passed. Native interaction, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#network-membership-and-scratchpad)
