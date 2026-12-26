# Calculation Pad

G15 owns `calculation-pad`. Exact `calc pad` emits `calc:pad` and opens `DialogCommand::CalculationPad`. The retained dialog owns the editor, layout and native host. `CalculationPadSession` owns the document incarnation, stable line IDs, source revisions, evaluation basis, current results and document options. The existing calculation engine remains authoritative. Daily-driver acceptance includes an independent floating attached presentation, concurrent use with other tools, and retention of the session and editor state across supported host changes. [Daily-driver windowing contract](../DAILY_DRIVER_WINDOWING.md)

| Criterion | Source-backed behavior |
| --- | --- |
| CALC-PAD-01 | Preserve source editing, caret/selection/scroll, undo/redo, syntax, completion, folding, navigation and exact current Find/Replace and rename decisions. Render results, diagnostics and dependencies against the correct physical lines. |
| CALC-PAD-02 | Preserve automatic evaluation, explicit manual Calculate and exact Cancel. Keep current/cached, pending and stale results distinct. Retain numeric and language semantics, bounded evaluation and explicit current-basis copy/navigation. |
| CALC-PAD-03 | Preserve independent wide/stacked split preferences and per-pane view, source/results configuration, validated literal input controls and stable output watches. Input mutation uses the same source and undo path. |
| CALC-PAD-04 | New/Open/Save/Save As, document chooser, dirty and conflict decisions use current identity and versioned atomic storage. Existing optional recovery stays incarnation/revision-fenced. Host moves retain the document and pending decision. |
| CALC-PAD-05 | Tools open owned [Examples & Reference](calculation-pad-reference.md), [Dependency Explorer](calculation-pad-dependencies.md), [Programmer Inspector](programmer-inspector.md), [Charts](calculation-pad-charts.md) and [Sensitivity Tables](calculation-pad-sensitivity.md) using exact current receipts and host rules. |

Select `calc_pad_is_an_exact_opener_and_inline_calculator_behavior_is_preserved`, `calculation_pad_opener_has_one_exact_typed_route`, `studio_usability_calculation_host_migration_preserves_cached_session_and_pending_decision`, `editor_updates_dependencies_errors_and_session_owned_keyboard_undo_redo`, `retained_manual_actions_keep_stale_results_read_only_and_resume_automatic`, `splitters_drag_in_both_layouts_and_save_once_on_release`, `configured_input_retained_manual_apply_and_stale_settings` and `saved_document_reopens_and_dirty_close_write_conflict_keeps_the_draft`. `G15-EGUI-PAD-DEPENDENCY` proves native two-line evaluation, current companion receipt, accepted navigation and dirty Discard. Retained GPUI editing, Find and Replace, Go to line, result-to-source navigation, Automatic and Manual evaluation, checked canonical and formatted Copy, Number format Settings and canonical document workflows have focused evidence. [Pad result format checkpoint](../CHECKPOINTS.md#p011-calculation-pad-result-formatting-and-copy-formatted-result) [Find and Replace checkpoint](../CHECKPOINTS.md#p011-calculation-pad-find-and-replace) [Source navigation checkpoint](../CHECKPOINTS.md#p011-calculation-pad-source-navigation) The retained GPUI Pad now uses an independent attached workspace frame alongside Notes and Hash. Frame close follows the retained document decision, and checked Go to Source reveals the source inside the Pad’s scroll surface. [Pad attachment checkpoint](../CHECKPOINTS.md#p011-attached-floating-calculation-pad) Checked Dock and Pop Out retain its document session and evaluator. Fresh window-bound controls carry the source, Find, Replace, Go to line and Save As editing state. Session settlement returns the document before any follow-up window effects. [Pad native host checkpoint](../CHECKPOINTS.md#p011-checked-native-calculation-pad-rehosting) Matched Windows replay verified Pop Out/Dock, recovery and cross-frontend readback, folding, Find and Replace, and ordinary keyboard and pointer editing. Companion tools, expanded editor and accessibility coverage, IME, and final acceptance remain open. [Paired Windows evidence](../evidence/visual/calculation-pad/README.md#matched-find-focus-and-pane-spacing) [Calculation Pad checkpoint](../CHECKPOINTS.md#p011-retained-calculation-pad-and-checked-documents)

## Visual reference

[The stock two-line Windows capture](../evidence/visual/calculation-pad/README.md) records the Source and Results layout and exact values.

Inline Compare supports typed inputs and result references with frozen shared context and guarded output. Bit and format companions remain pending. [Verification](../VALIDATION_LOG.md#downloads-handoff-and-calculation-comparison)

Programmer Inspector adds checked variable shifts, rotates, casts and annotated field ranges. [Verification](../VALIDATION_LOG.md#note-graph-pointer-ownership-and-programmer-inspector)

Inspector labels support checked JSON import and atomic export with document and host ownership. [Verification](../VALIDATION_LOG.md#inspector-labels-and-virtual-desktop-windows)

Inspector comparison uses frozen context with checked selection and copy leases. [Verification](../VALIDATION_LOG.md#programmer-inspector-comparison-and-retained-workspace)

Sensitivity Create and Remove use checked metadata and invalidate pending results. [Verification](../VALIDATION_LOG.md#datetime-rehosting-and-sensitivity-createremove)

## Calculation Pad Gesture Open

Exact Gesture Open retains the editor and recovery state. Focused verification covers warm focus and rollback on failed settlement. The route requests no evaluation or clipboard action. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#calculation-pad-exact-gesture-open)
