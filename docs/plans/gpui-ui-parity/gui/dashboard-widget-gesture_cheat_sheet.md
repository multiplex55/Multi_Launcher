# Gesture Cheat Sheet

G23 owns `dashboard-widget-gesture_cheat_sheet`. The `GestureCheatSheetWidget::settings_ui` callback owns the selected widget configuration draft through the Dashboard Editor.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-GESTURE-SHEET-01 | Preserve count, optional disabled rows, bound gestures sorted by usage and label, and current primary binding. Title opens the checked authoring route. The explicit checkbox applies an exact durable gesture toggle. |

Select `gesture_refresh_retains_last_good_recovers_and_deduplicates_self_write`, `focus_uses_typed_payload_and_missing_payload_falls_back_to_dialog` and `toggle_uses_typed_payload_while_missing_payload_is_claimed_no_op`. Keep gesture service disabled for fixture browsing.

Native and GPUI remain pending.

## Checked Gesture Cheat Sheet rows

Gesture Cheat Sheet uses stock bound-gesture filtering, configured disabled visibility, usage ordering, count, token formatting and primary binding labels. Current exact row receipts open the retained Gesture Editor focused on the gesture. Ambiguous or stale targets cannot deliver. Cheat Sheet toggle remains pending. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#calculator-membership-and-gesture-cheat-sheet-and-recent-cards)

## Checked Gesture Cheat Sheet checkbox

The checkbox uses the existing shared Gesture Editor mutation owner for a one-shot Enabled edit. Exact rendered old state, unique gesture identity, current source and layout, host and focus are checked before admission. Checked readback settles the mutation and refreshes the source; the separate row action retains its focus behavior. Stale, ambiguous or ineligible targets cannot mutate. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#window-search-membership-and-gesture-cheat-sheet-checkbox)
