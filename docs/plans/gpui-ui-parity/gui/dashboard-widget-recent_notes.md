# Recent Notes

G23 owns `dashboard-widget-recent_notes`. The `RecentNotesWidget::settings_ui` callback edits this slot's draft configuration through the Dashboard Editor. Runtime actions require the accepted current slot and dashboard pass.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-RECENT-NOTES-01 | Retain configurable count, tag, snippet and Panel/Dialog/Query modes. Use current modified order, title or alias, slug and current cache version. Query fills the literal `note open ` prefix. Truncate snippets at a UTF-8 boundary within the stock 120-byte limit. |

Stock and GPUI now use a shared projection. GPUI renders stored tile settings and checks the current slot, layout, note version and exact note on activation. Windows replay covered all three modes, the empty state, existing editor continuity and the Dashboard with Notes Search disabled. The GPUI Dashboard Editor has checked count, tag, snippet and open mode edits as well as a scoped Reset confirmation. The tag caret, history and visible scroll position survive Pop Out and Dock. Jump Mode traversal remains open. [Paired tile evidence](../evidence/visual/dashboard/README.md#recent-notes) [Paired Properties evidence](../evidence/visual/dashboard-editor/README.md#recent-notes-properties)
