# JSON Utility

G14 owns `json-utility`. The `json_utility` plugin sends `json_utility:open` for bare `json`, `json_utility:format` for `json format` or `json pretty`, and `json_utility:minify` for `json minify`. Typed Open initializes from valid protected clipboard JSON. Pinned reopen reuses the existing utility without initialization. The shared `JsonEditorState` owns the editor, projection worker and tree and search revisions. The egui `JsonUtilityDialogState` supplies the retained host, controls and repaint notification.

| Criterion | Source-backed behavior |
| --- | --- |
| JSON-UTIL-01 | Text edits the exact source. Format and Minify preserve object ordering, update the text only and show precise invalid input diagnostics without rewriting it. Clear resets, explicit Paste supports repair and Copy Result validates the exact current text. |
| JSON-UTIL-02 | Tree shows virtualized structured rows, typed key/index paths, branch expand/collapse, stable selection and bounded details. Copy Value, Copy Subtree and Copy JSON Pointer preserve their distinct typed data and escaping. |
| JSON-UTIL-03 | Search decoded keys, values or both literally and case-sensitively, clear search and wrap navigation. Reveal the exact current match. Preserve surviving typed expansion/selection and reject stale, pending or invalid snapshots for copy/details. |
| JSON-UTIL-04 | Preserve retained host, geometry, exact source/search revisions and coalesced worker. Typed fresh open resets the draft using its protected-source policy. Rehost/pinned reopen preserves current semantics and true close retires stale effects. |

Select `json_query_family_maps_to_general_format_alias_and_minify_intents`, `json_utility_dispatch_opens_the_requested_mode_without_other_side_effects`, `each_open_loads_only_valid_strict_clipboard_json_and_keeps_intent`, `parse_failure_preserves_exact_input_and_location_and_never_copies`, `worker_discards_stale_results_and_coalesces_pending_source`, `tree_copy_actions_are_explicit_and_keep_string_value_vs_subtree_semantics`, `tree_search_caches_matches_wraps_and_reveals_collapsed_results` and `pending_invalid_and_stale_snapshots_cannot_enable_tree_copy`. `G14-EGUI-STRUCTURED-TEXT` covers pinned native Text, Format, Tree search, exact pointer and Minify. Matched Windows evidence remains pending for clipboard initialization and effects, host transitions, and the GPUI workflows.

## GPUI Text workspace

The Kit editor opens from the stock typed Search provider in an independently movable and resizable attached window beneath anchored Search. Format, Minify, Paste, Clear and Copy Result use the shared editor and protected clipboard backend. Explicit typed reopen resets source and intent. The view serializes clipboard work, coalesces rapid reopens to the newest request and checks editor generation and native visibility before effects and publication. Clear focuses the editor. True Close drops the source and projection worker, and restart review includes any active text draft.

Verify typing and Unicode, exact Format and Minify, valid versus invalid or protected initial clipboard, explicit Paste and Copy, rapid reopen, hide/minimize, Clear focus, Escape, and close/restart in the paired Windows candidate at 1516 × 937. Add the Tree, saved mode and pin criteria in the current G14 batch.

## GPUI Tree and retained host

The docked Tree uses bounded virtual rows with source-generation and node identity, typed branch and selection actions, literal Keys, Values or Both search, match navigation and reveal, and bounded Details. Copy Value, Copy Subtree and Copy JSON Pointer bind the exact current selection, with a separate Tree revision so Text clipboard actions keep their source authority. The wide paired fixture exercises a long result range and an escaped pointer.

The JSON editor session and clipboard lane live in one retained owner. Window-bound mounts own their local editors, focus and subscriptions. GPUI has checked native Pop Out and Dock, independent attached geometry, tracked native geometry and retained Text and Tree editor history, selection and working state. Saved pins mount passively without clipboard initialization. Pinned workspace close is refused. A checked top toolbar unpin preserves unrelated Settings and closes the exact current workspace after acknowledgement. Matched Windows evidence covers the ordinary editor and window controls. Real clipboard effects, IME, and broader native cases remain open. [Paired visual evidence](../evidence/visual/json-utility/README.md)

## GPUI scoped Jump

Source, Format and Tree Search hints focus their controls. A fresh activation invokes Format. A visible Tree row hint selects and focuses its exact current node without expanding or copying. Targets belong to the active mount and current viewport in Dock or Pop Out. Matched Windows replay and additional control targets remain pending. [Checkpoint](../CHECKPOINTS.md#g14-d-first-scoped-json-jump-targets)

## Passive pin toolbar and Tree Jump

Paired Windows verified focus-only toolbar hints, separate activation, retained hosts and Tree search, branch, match and pointer behavior. Clear is undoable in GPUI, with more granular steps than stock. Compact Tree details are reachable by scrolling. UI Automation focus and native clipboard delivery remain open. [Evidence](../VALIDATION_LOG.md#g14-p110-json-utility-passive-pin-jump-stock-baseline)

The [label clearance replay](../VALIDATION_LOG.md#g14-json-and-xml-jump-label-visibility) verified readable tested labels, two-letter hints, compact wrapping and immediate Tree Jump after scrolling a focused row away.

The [grip resize replay](../VALIDATION_LOG.md#g14-attached-json-and-xml-grip-jump) verified immediate Jump after mouse and keyboard resize and /items retained through Pop Out and Dock.

## Passive Unicode repair

Paired Windows verified exact malformed input preservation, retained Unicode search and repaired escaped pointers through Pop Out. An unavailable Tree keeps the query, shows inline guidance and omits hints for disabled branch, Copy and traversal controls. Copy and Paste remained inactive. Wider acceptance stays open. [Evidence](../VALIDATION_LOG.md#g14-p110-json-passive-unicode-repair-stock-baseline)

Paired input replay restored the exact fixture after Ctrl+Z followed by Ctrl+Shift+Z, and after Ctrl+Z followed by Ctrl+Y. [B01 replay](../VALIDATION_LOG.md#b01-pad-controls-and-file-review)
