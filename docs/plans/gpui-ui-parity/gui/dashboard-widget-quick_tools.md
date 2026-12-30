# Quick Tools

G23 owns `dashboard-widget-quick_tools`. The `QuickToolsWidget::settings_ui` callback edits this slot's draft configuration through the Dashboard Editor. Runtime actions require the accepted current slot and dashboard pass.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-QUICK-01 | Keep configured columns, visible rows, item order and per-item Auto submit. Preserve legacy normalization, stable duplicate row identity, scroll/clipping and responsive sizing. Manual mode fills the query. Auto mode uses the first-result command under the same action ownership. |

Select `actions_obey_manual_auto_submit_and_whitespace_contracts`, `responsive_grid_bounds_buttons_and_keeps_duplicate_ids_when_resized_and_scaled` and `quicktools_jump_focus_then_enter_activates_manual_and_auto_actions_once`. Use an inert manual query for native testing.

## Current button and handoff behavior

Buttons retain the configured order and duplicate occurrence, truncate to the available cell width, and show the full label on hover. Auto buttons show the `↵` marker and identify Auto submit in their tooltip and accessible label. Focus scrolls the button into view. The stock button behavior is in [Quick Tools](../../../../src/dashboard/widgets/quick_tools.rs) and GPUI rendering is in [Dashboard](../../../../src/gpui_frontend/dashboard.rs).

Manual activation sets the query without executing it. Auto activation uses the Dashboard source to set the query and request the current first result once. Both require the current dashboard action and matching slot, index, occurrence and action. Auto additionally checks the painted snapshot and native host across the handoff. Invalid auto queries are rejected. Unsupported or incomplete results remain available for manual Search. See [Quick Tools handoff](../../../../src/gpui_frontend/dashboard/quick_tools.rs). The [priority integration](../VALIDATION_LOG.md#b01-priority-usability-integration) passed 538/539 on the first run, with the unrelated stock Notes stack overflow passing in a process-local larger-stack rerun. [Windows replay](../VALIDATION_LOG.md#b01-priority-windows-replay) verified Auto Submit for Calculation Pad, Note, Diff, Diagram Studio, Timer and File Operations, plus manual Note query fill. Other action families and full widget acceptance remain open.

`G23-EGUI-DASHBOARD-QUICK-TOOLS` verifies the actual configured query-only action and selected Quick Tools settings callback. GPUI projects legacy and current manual entries in stock order, retains exact duplicate occurrence, and uses the typed Query Set outcome without submitting. The [priority replay](../VALIDATION_LOG.md#b01-priority-windows-replay) covers manual Note fill and selected Auto Submit actions. Remaining Properties and widget Jump stay open. [Dashboard checkpoint](../CHECKPOINTS.md#p101-retained-dashboard-with-active-timers-and-manual-quick-tools)

## Asynchronous Calculator ExecuteFirst

Quick Tools awaits the checked non-Omni Calculator publication for its exact original source and query, and activates only the current ranked first result through the canonical launcher route. Unsupported or empty results leave the query for manual Search. Stale receipts and programmatic echoes cannot duplicate activation. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#manual-connector-routes-and-calculator-quick-tools)

## Terminal Omni ExecuteFirst

Quick Tools can activate the exact current ranked first supported Omni child from a complete installed terminal projection. The issued source and association basis are checked before canonical activation. Incomplete, unsupported or empty results remain in Search for manual action. Provisional arrival remains pending. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#connector-point-dragging-and-terminal-omni-quick-tools)

## Cold Omni ExecuteFirst

Quick Tools accepts the exact in-flight Omni app-catalog completion with expected catalog and result generations, complete unchanged other sources, and current association and membership basis. Canonical ranked-first activation is one-shot. Unsupported or incomplete results remain in Search for manual action. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#connector-endpoint-reconnect-and-cold-omni-quick-tools)

## Asynchronous Window Switch ExecuteFirst

Quick Tools awaits the exact Window Search provisional request. The terminal owner, adjacent result generation and exact rank-zero Switch row authorize canonical window activation once. Close and unsupported first results remain available for manual Search, with stale receipts and matching programmatic echoes unable to repeat activation. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#mermaid-viewer-hosting-and-asynchronous-window-switch-quick-tools)

## Asynchronous typed File Search ExecuteFirst

Quick Tools awaits the exact single-flight File Search probe and adjacent terminal result generation. Only the rank-zero current typed Start or SetMode receipt authorizes canonical activation. Source admission is one-shot and matching programmatic echoes cannot repeat it. Unsupported results remain available for manual Search. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-viewer-and-asynchronous-file-search-quick-tools)

## Listed Temporary File Open ExecuteFirst

Quick Tools accepts the exact single-flight complete Temporary File scan. Only the current rank-zero actual listed Open receipt authorizes canonical checked native activation and history. Incomplete scans remain available for ordinary manual Search, while strict Designer scanning is preserved. Source receipts and matching programmatic echoes protect one-shot activation. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-presets-and-listed-temporary-file-quick-tools)

## Terminal Process Switch ExecuteFirst

Quick Tools activates only the current rank-zero checked Process Switch from an exact fresh, complete installed projection with known identities. The canonical native path revalidates PID birth and uses existing history. Kill, unknown or ambiguous candidates, unsupported first results and cold or refreshing Process sources remain manual. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-canvas-clipboard-and-terminal-process-switch-quick-tools)
