# System Controls

G23 owns `dashboard-widget-system_controls`. The `SystemControlsWidget::settings_ui` callback owns this slot's configuration draft through the Dashboard Editor.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-SYS-CONTROL-01 | Preserve refresh and current brightness, volume, mute and power plan. The sliders and selectors issue immediate typed system actions with the exact current value or plan GUID. Keep optimistic display changes scoped to the current snapshot. |

Use settings-only or a fake system snapshot/action sink. Select `brightness_legacy_protocol_preserves_raw_integer_and_dialog` and `migrated_volume_power_and_todo_cases_use_owned_commands`.

Native and GPUI remain pending.

## System Controls first slice

Brightness and power plan are read-only. Master level and mute use the shared checked action lane. Configuration editing and remaining effects remain pending. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#sysinfo-membership-and-system-controls)

## Power plan and refresh

Checked power plan selection validates the exact GUID, active plan and readback, including legacy alias handling. Typed stock refresh controls retain their configuration. Brightness effect remains pending. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#recycle-membership-and-system-controls-power-plan)

## Shared Brightness read-only

Brightness uses the shared inventory and pane queue with cancellation for read-only display. All-target Brightness Set remains pending. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#system-membership-and-shared-dashboard-brightness)

## All-monitor Brightness

Brightness uses the shared all-target helper with cancellation, partial and unknown outcomes, and readback. Stale Manual state requires refresh. Focused verification used fake hardware. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#all-monitor-brightness-and-dashboard-diagnostics)
