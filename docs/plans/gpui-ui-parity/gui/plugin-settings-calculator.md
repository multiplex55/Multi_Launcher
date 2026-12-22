# Calculator Plugin Settings

G15 owns `plugin-settings-calculator` in the common Settings host. Feature effects stay with the existing runtime owner.

| Criterion | Source-backed behavior |
| --- | --- |
| CALCULATOR-SETTINGS-01 | Preserve the disabled-by-default save-on-enter checkbox, immediate provider behavior and durable profile save. Preserve history semantics for scalar calculations, including deferred recording when enabled. Calculation Pad routing remains independent. |

Select `calc_pad_is_an_exact_opener_and_inline_calculator_behavior_is_preserved` and `missing_initializes_but_malformed_rejects_mutations_unchanged`. Use a synthetic history store.

The common Settings Search target reveals Save on Enter in both frontends. GPUI applies edits live, preserves the draft through native Settings Pop Out and Dock, and persists the canonical boolean only through Save. Windows verified search-time history when off and deferred history after Cancel, Save and reopen when on. The separate Calculation Pad route remained available. [Matched evidence](../evidence/visual/inline-calculator/README.md)

The Dashboard Quick Tools non-Omni Calculator route uses the checked asynchronous search publication and the existing canonical Calculator activation and history owner. Settings or membership changes retire stale automatic submissions. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#manual-connector-routes-and-calculator-quick-tools)

## Calculator Enabled membership checkpoint

Checked Enabled membership fences initial, queued and terminal Calculator Search through effective membership. Revoked history and Quick Tools authority cannot revive, while a previously accepted history append drains the existing lane before new work starts. Calculation Pad workspace and DropCalc retain independent ownership. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#calculator-membership-and-gesture-cheat-sheet-and-recent-cards)
