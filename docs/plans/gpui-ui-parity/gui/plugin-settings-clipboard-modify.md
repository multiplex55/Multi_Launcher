# Clipboard Modify Plugin Settings

G13 owns `plugin-settings-clipboard-modify` in the common Settings host. Feature effects stay with the existing runtime owner.

| Criterion | Source-backed behavior |
| --- | --- |
| CLIP-MODIFY-SETTINGS-01 | Preserve the common draft's hide-after-apply, bounds, navigation, split, filter and sort. Its special controls open the utility, open or reload the separate config and confirm a factory reset. These operations retain their existing effects and owner checks independently of the preference draft. |

Select `clipboard_modify_settings_round_trip_editor_conversion` and `migration_and_factory_reset_create_backups`. Use synthetic preferences and keep clipboard capture and destructive operations uninvoked in passive inspection.

The current source reads the hide preference and legacy dialog dimensions. The navigation width, split, filters and management sort serialize in Settings, but their runtime consumers are unconfirmed.

The stock **Hide Launcher after applying template or pipeline** control is available in retained GPUI Settings. Settings Search targets the control. A verified Save updates future named template and pipeline runs. Focused tests cover the canonical setting, acknowledgement and execution policy. Settings also opens the exact existing configuration file and reloads a stable current-schema catalog into Search and the retained utility. Paired Windows replay and the remaining settings stay open. [Configuration checkpoint](../CHECKPOINTS.md#p007-p014-checked-clipboard-modify-configuration) [Clipboard visibility checkpoint](../CHECKPOINTS.md#p007-p014-live-clipboard-modify-named-apply-visibility)

GPUI offers an explicit factory reset confirmation. Cancel retires the confirmation without a write. The authorized reset keeps the exact displaced configuration as a timestamped backup and publishes defaults only once the destination is clear. A competing occupant is preserved, and a stale result cannot replace the live catalog. Manual restoration from the backup is available after interruption. Paired Windows replay confirmed exact defaults and backup bytes in both frontends and verified that GPUI Cancel leaves the original alone. Opening confirmation now scrolls both decisions into view at the default Settings size. Matched visual presentation remains open. [Scoped evidence](../VALIDATION_LOG.md#p007-checked-clipboard-modify-factory-reset) [Paired Windows replay](../VALIDATION_LOG.md#clipboard-modify-factory-reset-paired-windows-replay)
# Layout preference evidence

Checked membership and sparse layout settings passed focused tests. Fresh sizing respects size preference states and retained geometry. Native acceptance remains pending. [Verification](../VALIDATION_LOG.md#clipboard-modify-preferences-and-plugin-membership)
