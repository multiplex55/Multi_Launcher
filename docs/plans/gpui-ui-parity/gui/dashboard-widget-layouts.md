# Layouts Widget

G23 owns `dashboard-widget-layouts`. The `LayoutsWidget::settings_ui` callback owns the selected widget configuration draft through the Dashboard Editor.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-LAYOUTS-01 | Preserve refresh modes, timing, health and autosave, current worker snapshot and selected draft. Check exact current import/export, restore, rename and delete effects. Health and dry-run can enumerate windows, and Restore moves them. |

Select `active_layout_is_selected_from_worker_snapshot`, `mutation_merges_external_edit_and_stale_refresh_cannot_replace_it` and `cancelled_export_is_not_queued`. Disable health and use a synthetic layout for passive review.

Native and GPUI remain pending.

Named Save/Load and dry run use checked reviewed snapshots. Remove, List and Edit remain pending. [Verification](../VALIDATION_LOG.md#task-manager-and-layout-save-load)

List, Remove and Edit use checked snapshots and storage authority. [Verification](../VALIDATION_LOG.md#keys-search-and-layout-management)

The card shares the current Layouts read and health owners and checks the exact snapshot version and path for Restore admission. Focused verification passed without native restore. Configuration and metadata, Dry Run, Edit, rename, import/export and autosave remain pending. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#task-manager-membership-and-layouts-restore)

Rename, duplicate, update and revert use checked captured bytes and shared flight ownership. Drafts and IME ownership are retained. Focused verification passed. Delete, import/export, autosave, Dry Run and Edit remain pending. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#ip-membership-and-layouts-crud)

Delete, Dry Run and Edit use shared checked source and draft authority. Delete requires confirmation. Dry Run reports without restoring windows. Focused verification passed without native effects. Import/export and autosave remain pending. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#timestamp-membership-and-layouts-auxiliary-actions)

Import/export and autosave use typed settings, retained drafts and checked file authority. Destination identity, bytes, aliases and no-clobber publication are checked. Focused verification passed without a native picker. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#notification-inbox-membership-and-layouts-file-actions)

Direct Layout membership preserves this card's independent shared flight and drafts. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#layout-membership-and-plugin-home-search)
