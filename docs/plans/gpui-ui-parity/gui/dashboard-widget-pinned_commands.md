# Pinned Commands

G23 owns `dashboard-widget-pinned_commands`. The `PinnedCommandsWidget::settings_ui` callback edits this slot's draft configuration through the Dashboard Editor. Runtime actions require the accepted current slot and dashboard pass.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-PINNED-01 | Resolve the ordered selected keys against current Action, Favorite and legacy entries. Keep independent List/Grid, add/remove choices, duplicate row identity and cache invalidation. Activation sends the current complete Action and label query override. |

Paired Windows replay verified exact query pins, saved document activation and native Favorite refresh. Properties supports exact duplicate rows, ordered Action and Favorite choices, List/Grid, scoped Save and byte-identical discard. Native Pop Out and Dock preserved the active draft. Confirmed Reset returned to List, reseeded the first current Favorite and left the saved layout intact in both frontends. Other action families and remaining geometry differences are open. [Properties replay](../evidence/visual/dashboard/README.md#pinned-commands-properties) · [Reset replay](../evidence/visual/dashboard/README.md#frequent-commands-and-pinned-reset)

[Command-row Jump](../VALIDATION_LOG.md#p101-dashboard-command-row-jump) passed 24/24 grouped tests. Pinned hints use the stock opaque action identity, label override and duplicate occurrence. Both query pins and checked saved local documents use the existing action paths. Favorite document aliases receive no saved document authority. Both modes matched A for query fill and E for Pinned Beta. Fresh Return filled the query without appending History. Fresh document activation recorded the label query and exact Beta text file. The [paired evidence](../evidence/visual/dashboard/README.md#p101-command-row-jump) covers launcher confirmations and History. Viewer titles and native scrolling in Jump were not verified.

## Saved local folder activation

The [saved folder receipt](../VALIDATION_LOG.md#p103-dashboard-pinned-commands-saved-local-folder) passed 30/30 focused tests. Exact nonfavorite saved Actions and duplicate configured occurrences retain checked row authority. Literal directory, ancestor and reparse checks precede one effect. Nonempty arguments are rejected. Existing document, Fill, History-origin and provider Folder paths remain separate.

The handoff checks the literal directory path without establishing physical identity across replacement. Paired native verification remains pending while foreground access is unavailable.

## Saved HTTP(S) URL activation

The [saved URL receipt](../VALIDATION_LOG.md#p103-dashboard-pinned-commands-saved-http-urls) passed 35/35 focused tests. The shared typed SavedPin path validates the exact nonfavorite canonical URL Action and sends the original literal value without parameters. The existing strict validator rejects malformed URLs and credentials. A post-COM claim checks the durable pin, catalog and layout before the effect. Success retains the stock label alias for auditing.

Paired native verification remains pending. Use only an owned loopback endpoint to check percent escapes, query and one exact History and Usage entry. Saved local executable pins remain separate.

## Saved local application activation

The [saved application receipt](../VALIDATION_LOG.md#p103-dashboard-pinned-commands-saved-local-application) passed 44/44 focused tests. Exact canonical nonfavorite local .exe pins use authored arguments, inherited working directory and the checked direct application launcher. The final claim checks durable catalogs, layout, file, ancestors and argv. History and Usage follow success only.

Native paired verification remains pending. The prepared child fixture should be checked by exact owned PID, argv and title, with one matching History and Usage entry. Cleanup is limited to that fixture.
