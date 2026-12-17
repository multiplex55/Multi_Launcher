# Choose Launcher Action

G19 owns `mkmacro-launcher-picker`. In the [Action Editor](mkmacro-action-editor.md), Run Program or Launcher Command can open the picker against the existing authoring action snapshot. The picker owns search and current selection. The initiating editor owns the exact typed field and local draft.

| Criterion | Source-backed behavior |
| --- | --- |
| MK-LAUNCHER-PICKER-01 | Search labels, descriptions, actions and arguments with stable source-index ordering. Keep the scoped eligible program or query rows, keyboard/pointer selection and current focus. Use Selected Program/Use Query Suggestion transfers exact fields. |
| MK-LAUNCHER-PICKER-02 | Preserve parsed program arguments and existing working directory. Explicit conversion asks Use Launcher Query instead or Keep Run Program. Accepted conversion changes the typed local action. Validate current action source and same editor/macro/step/draft before applying. |
| MK-LAUNCHER-PICKER-03 | Cancel/Escape clears the child and preserves its parent draft. Invalid, stale or retired requests have no effect except actionable feedback. Apply/Save/execution belong to their respective owners. |

Saved Program transfer and explicit conversion into the checked typed Run Program draft are implemented. Untouched parsed argument boundaries and the working directory are preserved; conversion requires the user's choice, and stale/retired picker requests cannot mutate a replacement draft. The focused hosted test batch exercised actual editor fields and shared transfer receipts; fast-dev Nextest passed 14/14 and independent review completed. No Program was executed. This is not native or visual acceptance: native Apply/Cancel, rehosted argument input and stale-callback replay remain pending. See the [validation receipt](../VALIDATION_LOG.md#g19-saved-program-transfer-and-explicit-conversion).

The picker contract's focused cases include `mkmacro_picker_chrome_keeps_confirmation_and_actions_above_long_results_without_mutation`, `matching_covers_every_field_case_insensitively_and_is_stable`, `process_transfer_parses_quotes_and_respects_working_directory`, `unsafe_resolved_targets_are_not_raw_queries` and `stale_picker_request_does_not_mutate_draft`. The precise test filter and candidate identity were not included in the supplied receipt; use [STATUS](../STATUS.md) for current continuation.
