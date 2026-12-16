# Frequent Commands

G23 owns `dashboard-widget-frequent_commands`. The `FrequentCommandsWidget::settings_ui` callback edits this slot's draft configuration through the Dashboard Editor. Runtime actions require the accepted current slot and dashboard pass.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-FREQUENT-CMD-01 | Retain the configurable row count and descending usage order. Resolve a current Action when available and preserve the existing fallback command wire and exact query override. |

GPUI renders the configured count and ranks rows by the shared usage counter. It resolves the first exact saved wire and its query arguments, with the stock literal fallback for query wires. It rechecks the slot, usage and action snapshots before activation. GPUI uses the wire to break equal counts deterministically. Stock iteration does not define a stable order for ties.

The [paired Windows replay](../evidence/visual/dashboard/README.md#frequent-commands-and-pinned-reset) exercised two identically labeled rows with different query arguments. Frequent Commands Properties, non-query dispatch and compact native scrolling remain open.

## Saved local application activation

The [saved application receipt](../VALIDATION_LOG.md#p103-dashboard-frequent-commands-saved-local-application) covers the exact first canonical saved Action under ranked wire, index, count, Usage and layout authority. The checked direct launch preserves authored argv and verifies the file and ancestors at effect time.

Worker-staged Usage recovers the current ranking after a preclaim mismatch. Successful audits publish the committed map only against the same baseline. Failed audits do not invent increments. Native paired verification remains pending while foreground access is unavailable.

## Saved folders and HTTP(S) URLs

The [saved Folder and URL receipt](../VALIDATION_LOG.md#p103-dashboard-frequent-commands-saved-folders-and-http-urls) passed 39/39 focused tests. The first exact canonical saved Action is checked against the ranked wire, index, count, full Usage and layout. Folders require verified local directory evidence. URLs use the strict literal validator. Fallback wires carry no saved Action authority.

The checked effect retains success-only History and Usage and the existing worker-staged Usage recovery. Native paired verification remains pending under the foreground blocker.
