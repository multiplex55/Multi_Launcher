# Favorite Snippets

G23 owns `dashboard-widget-snippets_favorites`. The `SnippetsFavoritesWidget::settings_ui` callback owns this slot's configuration draft through the Dashboard Editor.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-SNIP-FAV-01 | Preserve count and original order of applicable favorites, without exposing hidden snippet contents. Dispatch the exact full wire and args under the current accepted favorite. Copy and run remain explicit. |

Use inert synthetic favorites or a fake sink. Select `snippet_run_action_round_trips_alias_bytes_and_rejects_invalid_encoding` for the alias contract.

Native and GPUI remain pending.

## Favorite Snippets checked actions checkpoint

Favorite Snippets retains stock clipboard, snippet and query:cs filtering, configured count, order and exact duplicate occurrence. Checked actions include named Snippet Run with a healthy exact alias, literal Clipboard SetText without NUL or action arguments, and manual Query Set for stock snippet-query rows. Current source, layout, host, membership and applicable capabilities protect the operation. Unsupported management, history-copy, malformed and argument-bearing favorites remain displayed with disabled actions. Focused verification passed. Wider action parity, native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#processes-membership-and-favorite-snippets)
