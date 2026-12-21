# Volume Widget

## GPUI checkpoint

Visible per-slot refresh and sparse settings are implemented. Master adjustments validate endpoint and observed level before admission. Process observations distinguish unavailable data and unknown mute state. Process writes, mute-active, slider interaction and native acceptance remain pending. [Verification](../VALIDATION_LOG.md#designer-missing-and-dashboard-volume)


G23 owns `dashboard-widget-volume`. The `VolumeWidget::settings_ui` callback owns this slot's configuration draft through the Dashboard Editor.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-VOLUME-01 | Preserve master level, current sessions, refresh, Mute Active and per-session level and mute. Actions apply immediately to real audio state. Check current PID and preserve the widget's existing slider and mute behavior. |

Use a synthetic volume snapshot and fake dispatch. Select `migrated_volume_power_and_todo_cases_use_owned_commands`, `search_mute_active` and `search_pid_level`.

Native and GPUI remain pending.

## Session controls

Level and mute controls bind endpoint, session instance and process birth. Unavailable rows are isolated, duplicate and expired identities reject writes, and one-shot writes verify readback. Mute-active, sliders and native acceptance remain pending. [Verification](../VALIDATION_LOG.md#designer-temporary-files-and-dashboard-session-volume)

Mute Active checks the actual foreground HWND, PID, TID and process birth, then sets the unique matching session to muted with one-shot admission and readback. Ordinary Dashboard clicks focus the launcher. Without a unique launcher audio session the action is unavailable. Native audio and slider interaction remain pending. [Verification](../VALIDATION_LOG.md#indexed-gesture-and-mute-active)

Master and session sliders preserve focus across readback for the same identity. Changes remain local until release, which uses checked absolute writes and readback. Hidden, stale or canceled interactions retire their sender. The thumb is independently disabled when unavailable. Native pointer, keyboard and accessibility acceptance remain pending. [Verification](../VALIDATION_LOG.md#saved-gesture-associations-and-volume-sliders)
