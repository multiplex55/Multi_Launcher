# Dashboard Diagnostics

G23 owns `dashboard-widget-diagnostics`. `DiagnosticsWidget` renders this registered slot from the current dashboard state.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-DIAGNOSTICS-01 | Show current frame, cache and refresh measurements or the unavailable state. Include a current snapshot when this slot exists. There is no settings callback or dispatched action. |

Select `frame_metrics_throttle_until_interval` and `widget_refresh_flags_throttle_over_threshold` for the measurement model.

Native and GPUI remain pending.

## Diagnostics checkpoint

The configured card samples retained cache counts and measured GPUI card construction through the shared diagnostics collector. Unavailable counts remain distinct from zero. FPS and presentation frame timing remain unavailable without reliable GPUI metrics. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#all-monitor-brightness-and-dashboard-diagnostics)
