# Launcher Result Context Menu

G05 owns `launcher-result-context-menu`. The root list and grid attach the same semantic popup to the exact rendered row.

| Criterion | Source-backed behavior |
| --- | --- |
| CONTEXT-MENU-01 | Resolve current universal actions with disabled reasons and retained Action/query context. Closing the menu precedes deferred typed dispatch. Preserve exact row ownership when scrolling, changing layouts or replacing a result. Radial authoring and live-query actions use separate typed routes. |

Select `root_list_context_menu_owner_stays_with_its_absolute_row_offscreen`, `root_grid_popup_owner_retains_complete_row_without_retargeting` and `context_menu_resolves_semantic_actions_with_list_grid_parity`.

`G05-EGUI-LIST-CONTEXT-EXACT-FAVORITE` verified List right-click targeting while a different row was selected, cancellation with Search and selection retained, and the Beta Favorites draft and save through the real form. `G05-EGUI-GRID-CONTEXT-EXACT-DRAFT` verified the corresponding visible Grid route, exact row 06 radial submenu and Favorites draft, and cancel without a store write. Offscreen popup retention and native GPUI remain pending. [Validation log](../VALIDATION_LOG.md#g05-result-context-menu-native-baseline)

## First native result context menu checkpoint

After Quick Help, implement the real **Add to Favorites** route with the G06 [Favorites editor](favorites-editor.md) draft, Save and Cancel. Both List and Grid use `render_launcher_result_cell`. Admit secondary input there against the current render generation and absolute row. Capture the exact Search text, full Action, source, root visibility revision and prior focus. Recheck the current row and payload after deferred open and again after the popup dismisses, before dispatch. Right-click leaves the keyboard-selected row, Search and normal activation unchanged.

Use the existing `ActionTargetResolver` and `UniversalActionRegistry` with the context-menu surface and actual loaded catalog and aliases. Show the resolved Add to Favorites action for a persistent target. Deliver its existing `UniversalUiIntent::AddFavorite` with click provenance exactly once after dismissal. Use a root-owned anchored Kit `PopupMenu` outside the results scroller, because the stock row wrapper retires once the original press point leaves that row's bounds. Ordinary scroll keeps the exact row receipt. Query replacement, root hide and a competing popup retire it. Scope Escape, outside click and focus restoration to the current owner. Pinning, repair, radial authoring and the action sheet have separate owners and criteria.

The first Favorites companion loads its real browse state and opens a prefilled draft, with exact label, command and optional arguments. Reuse the egui prefill resolution by command and equal optional arguments, then case-insensitive label, then append. Use the canonical `load_favs` and `update_favs` transaction and compare the original entry with the latest store when saving. Keep unrelated entries, preserve exact nonblank payloads, and report stale target, conflict, malformed input and save failures through the current panel receipt. Preserve legacy multiline text with a compatible editor or explicit availability handling. Cancel leaves the app in the Favorites browse state with the original store, and acknowledged Save shows the real committed row. Admitted saves use existing restart and quit ownership. The focused checkpoint covers the real prefilled form and resulting browse row.

Use the existing List and Grid popup ownership, resolution, Favorites prefill and malformed-store tests, plus focused GPUI cases for exact targeting, scroll, stale receipt, dismiss-before-dispatch and one accepted action. Use the owned KMarker and PageFixture catalogs with both Paste Sequence shortcuts disabled. On Windows, right-click Beta while Alpha is selected, cancel while retaining the query and selection, then reopen and save the exact Beta draft as one canonical entry. In Grid, open row 06 while row 01 is selected, verify the exact draft and cancel with the Favorites store absent. Exercise an offscreen origin through actual scrolling and try a newer query or visibility change while the popup is active. Keep the launch and authoring receipts linked to these GUI records.

The first GPUI route passed the focused tests and native replay. The Grid popup stayed usable after the originating row scrolled offscreen and opened that exact draft. List Save committed one row and explicit egui read it back. Escape, outside click, newer Search and Cancel were witnessed. Radial authoring, pinning, repair and the action sheet have separate criteria. [Batch evidence](../VALIDATION_LOG.md#g05-c-and-g06-quick-help-and-favorites-batch)

## Direct Folder and Bookmark authoring

Persistent results expose Pin, Replace and Unpin in the row menu. Dispatch rechecks the exact row after dismissal and restores Search focus. The shared transaction verifies the previously captured pin before writing. [Windows pin replay](../CHECKPOINTS.md#g05-checked-result-context-menu-pin-authoring)

Matched Grid targeting verified that right-clicking Bravo while Alpha is selected writes Bravo's pin. The transaction preserves an externally updated pin when the open menu becomes stale. [Grid pin replay](../CHECKPOINTS.md#g05-grid-pin-targeting-and-feedback)

The direct Folder menu also exposes Repair target for the exact current row. Its deferred dispatch shares the attached form and checked Folder transaction with Ctrl+Enter. [Paired Folder Repair evidence](../evidence/visual/folder-repair/README.md)

Right-click a direct Folder or Bookmark result in List or Grid to open Set Alias or Remove through the existing checked owner. The popup captures the complete result and preserves the selected row. It checks direct provider origin, current membership and Search capability, and the exact current action again after dismissal. Successful secondary authoring refreshes Search while keeping the query, visibility and History/Usage. Paired Windows replay remains open. [Direct result menu checkpoint](../CHECKPOINTS.md#p003-p004-direct-folder-and-bookmark-result-menus)
