# Pinned Commands

G23 owns `dashboard-widget-pinned_commands`. The `PinnedCommandsWidget::settings_ui` callback edits this slot's draft configuration through the Dashboard Editor. Runtime actions require the accepted current slot and dashboard pass.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-PINNED-01 | Resolve the ordered selected keys against current Action, Favorite and legacy entries. Keep independent List/Grid, add/remove choices, duplicate row identity and cache invalidation. Activation sends the current complete Action and label query override. |

Paired Windows replay verified exact query pins, saved document activation and native Favorite refresh. Properties supports exact duplicate rows, ordered Action and Favorite choices, List/Grid, scoped Save and byte-identical discard. Native Pop Out and Dock preserved the active draft. Confirmed Reset returned to List, reseeded the first current Favorite and left the saved layout intact in both frontends. Other action families and remaining geometry differences are open. [Properties replay](../evidence/visual/dashboard/README.md#pinned-commands-properties) · [Reset replay](../evidence/visual/dashboard/README.md#frequent-commands-and-pinned-reset)
