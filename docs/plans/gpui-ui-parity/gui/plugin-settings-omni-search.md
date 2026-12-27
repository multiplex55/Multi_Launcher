# Omni Search Plugin Settings

G05 owns `plugin-settings-omni-search` in the common Settings host. Feature effects stay with the existing runtime owner.

| Criterion | Source-backed behavior |
| --- | --- |
| OMNI-SETTINGS-01 | Preserve the six default-enabled source groups for apps, notes, todos, calendar, folders and bookmarks. The callback owns a draft with existing malformed-input behavior. Save and provider reload apply the six flags to actual search. |

Select `settings_ui_reseeds_defaults_for_malformed_json` and `omni_results_keep_catalog_order_and_first_source_dedup`. Use synthetic catalog contents.

The retained GPUI Settings section uses the six stock controls and the typed destination focuses Search apps. Checked save preserves unrelated settings and updates the live provider after exact acknowledgement. Paired Windows replay remains open. [Omni category Settings checkpoint](../CHECKPOINTS.md#p006-omni-search-category-settings)

Checked Enabled membership blocks dirty or busy Omni settings and fences stale Omni receipts during persistence. Direct child settings and owners remain independent. [Verification](../VALIDATION_LOG.md#omni-membership-and-windows-overview)

## Paired Omni category persistence

Paired Windows verified that disabling Search notes changes only its category and enabling it again restores all six. GPUI section Save immediately refreshed mixed results while preserving the query. Stock used general Save and retained stale results until a query edit. [Evidence](../VALIDATION_LOG.md#g05-p006-omni-mixed-categories)
