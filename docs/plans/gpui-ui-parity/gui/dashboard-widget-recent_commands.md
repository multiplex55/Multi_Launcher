# Recent Commands

G23 owns `dashboard-widget-recent_commands`. The `RecentCommandsWidget::settings_ui` callback edits this slot's draft configuration through the Dashboard Editor. Runtime actions require the accepted current slot and dashboard pass.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-RECENT-CMD-01 | Retain the configurable row count, history order, timestamps and duplicate occurrence identity. Activation carries the exact original Action, arguments and query, from the current accepted dashboard pass. |

Paired Windows replay confirmed exact same-label saved documents and activation of the final row in a compact scrollable slot. Count Properties supports checked Save, discard and Reset, plus Pop Out and Dock with retained focus. GPUI accepts the saved targets supported by its checked History owner. History-only and internal actions, wheel and thumb details for both scroll axes, and the remaining editor layout differences stay open. [Paired replay](../evidence/visual/dashboard/README.md#command-card-alignment-saved-pins-and-count)

[Command-row Jump](../VALIDATION_LOG.md#p101-dashboard-command-row-jump) passed 24/24 grouped tests. Recent hints use the original action, arguments, query, timestamp and duplicate occurrence. Only rows admitted by the checked History replay path receive targets. A fresh activation still requires a current snapshot and supported saved action. Both modes matched D for the lower Recent Alpha entry. Fresh Enter recorded its original query and exact document. GPUI returned focus to Search after an external removal and refused stale activation. A subsequent chord did not immediately show fresh hints. The [paired evidence](../evidence/visual/dashboard/README.md#p101-command-row-jump) covers launcher confirmations and History. Viewer titles and native scrolling in Jump were not verified.
