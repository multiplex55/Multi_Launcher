# Notes Recent

G23 owns `dashboard-widget-notes_recent`. The `NotesRecentWidget::settings_ui` callback owns this slot's configuration draft through the Dashboard Editor.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-NOTES-RECENT-01 | Preserve count, snippet/tags, current cache order, exact slug and alias/title display. Keep its Panel open behavior. Existing byte-indexed snippet truncation needs Unicode verification even with snippet display off. |

Use one synthetic short Note. Select `note_cache_versioned_snapshot_pairs_revision_and_notes_during_publication` and `jump_mode_notes_rows_use_visible_slug_identity_and_fresh_enter_opens_exact_note`.

Native and GPUI remain pending.

## Distinct Notes Recent card checkpoint

Notes Recent projects stock count, ordering and independent snippet and tag display flags from the shared watched note owner. Exact slot, row, generation, request, version and unique note identity authorize checked panel opening with stock HistoryPolicy::Skip, leaving history and usage unchanged. Ambiguous or stale notes cannot open. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#browser-tabs-membership-and-distinct-notes-recent)
