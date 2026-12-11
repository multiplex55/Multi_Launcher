# Frequent Commands

G23 owns `dashboard-widget-frequent_commands`. The `FrequentCommandsWidget::settings_ui` callback edits this slot's draft configuration through the Dashboard Editor. Runtime actions require the accepted current slot and dashboard pass.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-FREQUENT-CMD-01 | Retain the configurable row count and descending usage order. Resolve a current Action when available and preserve the existing fallback command wire and exact query override. |

GPUI renders the configured count and ranks rows by the shared usage counter. It resolves the first exact saved wire and its query arguments, with the stock literal fallback for query wires. It rechecks the slot, usage and action snapshots before activation. GPUI uses the wire to break equal counts deterministically. Stock iteration does not define a stable order for ties.

The [paired Windows replay](../evidence/visual/dashboard/README.md#frequent-commands-and-pinned-reset) exercised two identically labeled rows with different query arguments. Frequent Commands Properties, non-query dispatch and compact native scrolling remain open.
