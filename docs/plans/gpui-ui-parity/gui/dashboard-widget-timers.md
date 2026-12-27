# Active Timers

G23 owns `dashboard-widget-timers`. The `ActiveTimersWidget::settings_ui` callback edits this slot's draft configuration through the Dashboard Editor. Runtime actions require the accepted current slot and dashboard pass.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-TIMERS-01 | Show live countdown order and optional latest completions. Retain count and completion settings, existing New Timer draft route and exact current timer Pause/Cancel actions. |

Select `new_timer_action_uses_existing_dialog_route_without_overrides` and `timer_pause_resume_and_cancel_preserve_heap_generation_without_worker`. Use an empty scratch scheduler or synthetic owner. GPUI uses the existing Timer session for live ordered rows and the checked New Timer draft. The widget's recent completions, row Pause and Cancel, Properties, Jump and paired Windows replay are open. [Dashboard checkpoint](../CHECKPOINTS.md#p101-retained-dashboard-with-active-timers-and-manual-quick-tools)

## Runtime row Jump

The [runtime row Jump receipt](../VALIDATION_LOG.md#p019-p103-dashboard-active-timers-runtime-row-jump) passed 17/17 focused tests. Pause and Cancel use the stock local ordering and focus before a separate checked activation. Countdown ticks preserve the exact occurrence identity. A cached button painted while the timer read was unavailable cannot rearm before a new live paint. Resume remains in Search.

Native paired verification of row focus and fresh Pause and Cancel remains pending because foreground activation was unavailable. The isolated profiles contain no seeded timers. No candidate native replay was performed.

## Active Timers Jump baseline

Both frontends ordered the earlier timer first and kept Jump hints focus-only until a fresh Return. Pausing Beta left Alpha as the only running row. Canceling Alpha cleared the running rows. Stock then offered the paused Beta under a fresh Cancel query. GPUI found Beta through Resume but omitted it from the Cancel query. Stock showed the root Jump prompt and invalid-hint feedback. GPUI lacked the banner and its badges overlapped labels. [Evidence](../VALIDATION_LOG.md#g23-p017p019-active-timers-jump-baseline)

## Corrected Jump and timer search

The corrected GPUI replay verified the root Jump prompt and invalid-key feedback, fresh Return for Pause and Cancel, and direct cancellation of the remaining paused timer. Timer and alarm lists showed ticking remaining time. List activation still used the original countdown in the toast, and empty-command suggestions differ. Hint overlap and full visual acceptance remain open. [Evidence](../VALIDATION_LOG.md#g23-p017p019-active-timers-jump-baseline)
