# Notes Graph Widget

G23 owns `dashboard-widget-notes_graph`. The `NotesGraphWidget::settings_ui` callback owns this slot's configuration draft through the Dashboard Editor.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-NOTES-GRAPH-01 | Preserve bounded graph, current note version, focus-controlled layout and exact slug links. The shared graph display is passive. Test changing the configured node cap against the cached link list. |

Use two generated linked Notes. Select `cached_graph_refreshes_only_when_notes_version_changes`.

Native and GPUI remain pending.

### GPUI retained graph

The card uses the shared watched Notes snapshot and graph engine with backlinks. The display limit defaults to 16 and clamps to 4–64. Each slot retains surviving node physics across source rebuilds and limit changes. Bounded visible animation uses one layout iteration per tick. Exact unique note links use checked Dashboard opening without history bookkeeping. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#window-close-and-notes-graph)
