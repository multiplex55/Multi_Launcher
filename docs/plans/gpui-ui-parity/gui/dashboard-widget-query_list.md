# Query List

G23 owns `dashboard-widget-query_list`. The `QueryListWidget::settings_ui` callback owns the selected widget configuration draft through the Dashboard Editor.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-QUERY-LIST-01 | Preserve input, row cap, descriptions, refresh and provider filters. Empty query makes no provider request. Current manual results wait for exact tickets and accept at most one follow-up. Activate the full Action and label query override. |

Select `manual_query_waits_for_every_exact_ticket_and_consumes_once`, `fresh_manual_query_with_no_ticket_does_not_schedule_follow_up` and `provider_actions_match_on_synchronous_and_snapshot_paths`. Use empty or synthetic-provider query.

Provider coverage and full acceptance remain open.

## Ordinary Properties

The selected-slot Dashboard Editor uses the shared Query List configuration for literal Query, count from 1 to 25, refresh mode and interval, conditional Minimum interval and Show descriptions. The editor retains pending fields across host transfer and settles them through checked Save and reviewed Reset. Manual to Auto retains the legacy no-op behavior.

Intentional seconds edits use the stock canonical millisecond conversion. Unrelated edits preserve the existing stored interval, avoiding repeated float conversion drift. Unique objects retain opaque siblings. Malformed scalar or array settings produce diagnostics, and ambiguous duplicates require reviewed Reset.

The [Properties receipt](../VALIDATION_LOG.md#p102-dashboard-editor-query-list-properties) covers this editor scope and the 87/87 grouped focused result. Provider queries, runtime results, actions and Jump registration remain separate. Paired Windows verification of text, fractional values, mode, descriptions, host transfer, Save and Reset Cancel remains pending while foreground control is unavailable.

## Runtime Stage 2

The [runtime receipt](../VALIDATION_LOG.md#p103-dashboard-query-list-runtime-stage-2) passed 20/20 grouped focused tests and covers the typed per-slot worker and exact stock `f list` read subset. Full filtered results precede Count, including zero. Descriptions are optional. Manual, automatic and throttled scheduling retain the stock policy.

Explicit activation is limited to an exact canonical unique saved Folder through the shared checked one-shot path. Provider invocation is read-only. Other commands, providers, actions and Jump remain open. Paired Windows verification remains pending while foreground control is unavailable.

## Omni saved documents

The [Omni receipt](../VALIDATION_LOG.md#p103-dashboard-query-list-omni-saved-documents) covers explicit `o list` through the installed apps-only lane. The checked saved local document classifier applies before Count. Activation uses the original typed Dashboard action and exact persisted layout and catalog checks. The corrected grouped run passed 25/25. Other providers and actions remain open. Paired native verification is pending.

## Properties parent Jump

The [parent Jump receipt](../VALIDATION_LOG.md#p019-dashboard-editor-query-list-parent-jump) passed 83/83 grouped focused tests. Query, Count, Refresh interval, the closed mode selector, conditional Minimum interval, Show descriptions and Reset participate in measured order. Blank Query retains the controls. Invalid settings expose Reset only. A focused control requires separate activation.

The mode popup suppresses the parent as soon as its list owns focus. Stale slot and mount, IME and drag handling have focused coverage. The [paired Windows replay](../VALIDATION_LOG.md#p019-query-list-properties-jump-windows-replay) verified Query focus and editing in the native editor. Accessibility focus readback remains open.

## Refresh mode child Jump

The [child Jump receipt](../VALIDATION_LOG.md#p019-dashboard-editor-query-list-refresh-mode-child-jump) passed 85/85 focused tests. The shared checked chooser retains exact Query List inputs and mount identity. Focus precedes activation. Keyboard activation keeps the menu open, pointer selection closes it, and Escape clears hints before closing the chooser. Manual to Auto retains the stock no-op behavior.

Both native editors retained Manual and the edited Query through Dock. Attached GPUI also restored the throttle interval after pointer selection. Stock attached replay remains open.

## Runtime Jump

The [runtime Jump receipt](../VALIDATION_LOG.md#p019-p103-dashboard-query-list-runtime-jump) passed 32/32 focused tests. Refresh and each measured intrinsic row button participate in stock order. Descriptions are excluded. Equivalent repaints retain exact handles; changed pages retire stale hints. Focus precedes separate checked Folder or saved local document activation.

The Windows replay below exercised the Folder route. No dispatch or provider selection changed.

## Folder runtime Jump Windows replay

Both frontends matched the Manual and Auto first-row and Refresh hints and opened the saved Folder row after Return. Exact Explorer address readback and full visual acceptance remain open. See the separate Calendar Search and saved-document receipts. [Windows receipt](../VALIDATION_LOG.md#p019-query-list-runtime-jump-windows-replay)

## Calendar Search

Query List can run a checked Omni Calendar Search. Refresh sits beside the heading. Paired Windows replay verified Jump activation and a persisted Calendar day after event selection. Corrected Windows replay matched stock completion with Dashboard enabled and disabled. Corrected paired replay verified right-adjacent A–I hints and fresh Return. Description overlap, path clipping and full visual acceptance remain open. [Hint replay](../VALIDATION_LOG.md#g23-scratchpad-jump-and-query-list-hints) [Evidence](../VALIDATION_LOG.md#g23-query-list-calendar-search)

## Saved document Jump

Both frontends showed the same saved document rows and Jump order. A fresh Return on the focused Manual Café Alpha row opened the exact disposable path in VS Code. Each launcher showed a single Launched toast and retained its layout file. GPUI hint badges still overlaid text. [Evidence](../VALIDATION_LOG.md#g23-query-list-saved-document-jump-windows-replay)
