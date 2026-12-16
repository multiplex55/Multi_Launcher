# Weather

G23 owns `dashboard-widget-weather_site`. The `WeatherSiteWidget::settings_ui` callback edits this slot's draft configuration through the Dashboard Editor. Runtime actions require the accepted current slot and dashboard pass.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-WEATHER-01 | Display configured location with the existing default. Retain editable location, default restore and URL template. An explicit widget action opens the generated external weather URL with the current query override. |

The [Properties panel](../VALIDATION_LOG.md#p102-dashboard-editor-weather-properties) and [Properties Jump targets](../VALIDATION_LOG.md#p019-dashboard-editor-weather-properties-jump) have separate editor evidence.

The [runtime card](../VALIDATION_LOG.md#p101-dashboard-weather-site-runtime) shows `Weather: <location>` and “Opens weather for the configured location.” The slot location takes precedence over the Dashboard default. Only absence of both yields `your city`. The GPUI association path validates HTTP(S) and requires a current slot and host at handoff.

The [paired Windows captures](../evidence/visual/dashboard/README.md#p101-weather-site-runtime) show both locations, Use default followed by an independent edit, and the saved location after a cold reopen. GPUI refreshed the live tile immediately. Stock retained its previous label until restart. The fake association tests covered accepted, stale and malformed targets. Windows refused the explicit loopback activation in both modes. Successful browser launch and native history publication remain unverified.
