# Pinned Query Results

G23 owns `dashboard-widget-pinned_query_results`. The `PinnedQueryResultsWidget::settings_ui` callback owns the selected widget configuration draft through the Dashboard Editor.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-PINNED-RESULTS-01 | Preserve provider selector, enabled or unavailable state, query, row limit and exact refresh modes. Scope manual updates to the selected provider's ticket. Run sends the original Action, while Fill Search sets its label as query. |

Select `jump_mode_pinned_result_focus_then_enter_preserves_widget_action_payload`, `unrelated_publication_does_not_arm_manual_provider_refresh` and `manual_request_consumes_own_later_publication_exactly_once`. Use a fake provider.

## Stage 2 runtime

The GPUI card reads the saved configuration. Defaults are `omni_search`, `o list`, six rows, 45 seconds, Auto and Run Action. An isolated Omni projection shares the installed provider, watched sources and ranking with Search. Each card owns its result slice and pending request. Direct `folders` uses the installed folders provider. Both paths share stock filter parsing and apply the row limit after filtering.

A new Manual card waits for Refresh. A saved change to an existing slot follows stock `on_config_updated` and schedules a refresh. A different card's response cannot satisfy the request. A stale completion releases the pending request without arming a new Manual query. Auto and Throttled use the stock interval and minimum wait. A disabled engine shows its settings diagnostic. An unavailable engine reports `plugin unavailable`. Empty cards retain the stock adjustment guidance.

Jump hints focus the Refresh button and supported rows. Fill sets the exact result label in Search. At the prior runtime checkpoint, Run required an Omni app result that matched the saved local document at the projected ordinal, current configuration, catalog and effect authority. Dashboard History receives the original action with its label as query override. Direct folder Run and other unsupported Run actions were visibly disabled at that checkpoint.

The [runtime receipt](../VALIDATION_LOG.md#p103-dashboard-pinned-query-results) records 30/30 focused tests and [paired Windows evidence](../evidence/visual/dashboard/README.md#p103-pinned-query-results). Both modes populated Auto after 4.5 seconds in the foreground and left Manual empty until Refresh. Beta filled Search without creating History. The filtered Omni document produced a single Dashboard entry with its original description, local target and label query. Viewer titles were not independently verified. Stock enabled the direct folder Run row, shifting later hint letters. The Refresh position and focus styling also differed.

Stale publication and Throttled timing have automated coverage only. Further provider and Run families, hardware-dependent cases and full visual acceptance remain open.

## Ordinary Properties

The Dashboard Editor retains the selected slot's provider, query, limit, refresh interval, mode, conditional minimum interval and Run or Fill choice. Checked edits preserve opaque settings and apply only through Dashboard Save. Numeric and text drafts transfer through Dock and Pop Out.

The [paired replays](../VALIDATION_LOG.md#p102-dashboard-editor-pinned-query-results-properties) verified the folder Fill configuration, query retention across provider changes, fractional intervals and matching decoded saves. The first GPUI suggestion list omitted `foldersize` because it used enabled sources where stock used installed sources. The correction passed focused tests and the Windows repeat. Both menus then listed `foldersize`, `folders list` and `folders` in order and replaced only Query on selection. Wider provider and action parity remains open.

The [parent Properties Jump replay](../VALIDATION_LOG.md#p019-dashboard-editor-pinned-query-results-parent-jump) verified the native control order, conditional Minimum, focus before opening menus and query transfer through Pop Out. The [child chooser replay](../VALIDATION_LOG.md#p019-dashboard-editor-pinned-query-results-child-chooser-jump) covers menu hints. Attached clipping and numeric focus behavior differ.

The [child chooser Jump replay](../VALIDATION_LOG.md#p019-dashboard-editor-pinned-query-results-child-chooser-jump) verified Engine, Suggestions, Mode and Click selection in both hosts. GPUI also rejected a removed focused suggestion after a watched update. Stock and GPUI expose different Engine lists. Placement, tint, accessibility presentation and attached Escape behavior differ.

## Direct Folder Run

The scoped Folder Run path checks the saved canonical folder row and its provider association before handing the exact path to Windows. Implicit defaults remain disabled until persisted. A Manual card needs Refresh if persisting the defaults did not change its projection.

The [first paired replay](../VALIDATION_LOG.md#p103-dashboard-pinned-query-results-direct-folder-run) verified focus before activation and one exact folder History entry per mode. The Search result after Run differed. The Search correction passed 19/19 focused tests. Corrected native alias readback remains pending after foreground activation failed. Other providers and action families remain open.

Direct Bookmarks selection now uses the enabled installed provider and checks the retained persisted page and exact unique row before HTTP(S) association dispatch. Fill Query remains available independently. Focused evidence and pending native verification are recorded in [validation](../VALIDATION_LOG.md#pinned-bookmarks-and-task-label-verification).

Direct Notes queries use isolated projections with current note, feature and Todo stamps. Checked Open revalidates the exact origin. Native interaction remains pending. See [verification](../VALIDATION_LOG.md#dashboard-notes-and-searchreplace-modes).

Direct Todo queries use checked stock rows and unique current IDs. Dialog/View navigation checks the exact publication and focus epoch. Fill Query remains independent. Mutation routes and native verification remain pending. See [verification](../VALIDATION_LOG.md#dashboard-todos-and-searchreplace-results).

Supported synchronous Quick Tools check the current first row, host and focus. Async and Omni remain pending. [Verification](../VALIDATION_LOG.md#dashboard-calendar-history-and-quick-tools)
