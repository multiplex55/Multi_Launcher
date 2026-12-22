# Media Controls

G23 owns `dashboard-widget-now_playing`. The `NowPlayingWidget::settings_ui` callback owns this slot's configuration draft through the Dashboard Editor.

| Criterion | Source-backed behavior |
| --- | --- |
| DASH-MEDIA-01 | Preserve individual Play, Pause, Previous and Next controls and settings. The current slot renders transport controls. Windows Play and Pause use the same toggle media key. |

Use a fake sink or observe controls without activation. Shared descriptor and typed route tests cover registration.

Native and visual acceptance remain pending.

### GPUI checked controls and settings

The four stock controls honor their individual visibility flags. Exact slot and layout receipts guard one-shot media dispatch. Checked settings preserve opaque fields and retain valid configuration across malformed live updates. Focused verification passed with a fake executor. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#recycle-clean-and-now-playing)
