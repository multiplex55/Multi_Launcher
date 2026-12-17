# Todo Widget

G23 owns `dashboard-widget-todo`. The `TodoWidget::settings_ui` callback edits this slot's draft configuration through the Dashboard Editor. Runtime actions require the accepted current slot and dashboard pass.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-TODO-01 | Retain count, progress, status, priority, tags, query suggestions and sort options, including legacy show_done. Keep exact row and accepted popup scope. Open uses the current Todo route. The explicit checkbox commits completion. Existing completion reloads by index, so reorder safety needs separate verification. |

Select `filters_combine_before_sorting`, `legacy_todo_widgets_are_migrated` and `jump_mode_dashboard_simple_controls_todo_filters_and_done_action`. Use an isolated stable-ID Todo.

The [paired Todo card replay](../evidence/visual/dashboard/README.md#todo-card) covers priority, status and tag filters, completion and Open todos. [Per-row Open](../VALIDATION_LOG.md#p1-dashboard-todo-per-row-open) verified checked editing of distinct and duplicate labels. [Properties](../VALIDATION_LOG.md#p019-dashboard-editor-todo-properties-parent-jump-mode) and [editor chooser hints](../VALIDATION_LOG.md#p019-dashboard-editor-todo-chooser-jump-mode) have separate paired evidence.

[Runtime parent Jump](../VALIDATION_LOG.md#p101-dashboard-todo-runtime-parent-jump) uses the shared Dashboard order for Status, minimum priority, Tags, Open todos and each eligible row’s checkbox and Open button. The row must still have the exact checked snapshot, visible unique ID and source position. Fresh activation invokes the ordinary control. The [paired Windows replay](../evidence/visual/dashboard/README.md#p101-todo-runtime-parent-jump) matched A–I, direct priority entry, both popup triggers and exact duplicate-label selection in both editor hosts. Only fresh Space on Home completed it. A 10 px drag changed GPUI priority to 10 and left stock at 0. The ordinary Dashboard prompt, focus styling and progress geometry remain open.

[Runtime filter chooser Jump](../VALIDATION_LOG.md#p101-dashboard-todo-runtime-filter-chooser-jump) checks the exact opening, trigger, snapshot and visible options. Status offers All, Open and Done. Tags starts with Clear tags followed by the sorted, deduplicated available tags. The [paired replay](../evidence/visual/dashboard/README.md#p101-todo-runtime-filter-chooser-jump) verified focus-only hints, keyboard edits that keep the popup open, pointer selection that closes it and two-stage Escape. Filters left Todo, Settings and Dashboard files unchanged. In a separate GPUI replay the watcher dismissed a stale focused tag before Return. Stock tag checkboxes and GPUI checked menu items differ in presentation and accessibility role. Multiple cards and long clipped tag lists remain open.
