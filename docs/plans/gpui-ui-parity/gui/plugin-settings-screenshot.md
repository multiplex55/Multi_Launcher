# Screenshot Plugin Settings

G18 owns `plugin-settings-screenshot` in the common Settings host. Feature effects stay with the existing runtime owner.

| Criterion | Source-backed behavior |
| --- | --- |
| SCREENSHOT-SETTINGS-01 | Preserve the typed path and folder chooser, save-on-copy, editor and auto-save choices. The common Settings draft owns edits until Save. The setting route itself performs no acquisition, file save or clipboard copy. |

Select `screenshot_plugin_settings_round_trip_syncs_editor_state` and the shared Settings catalog test. Use a generated scratch destination.

GPUI presents the controls in the Screenshot section of the common Settings host with section Save and Discard. Windows confirmed Settings Search, Browse cancellation, draft discard, live Save, retained draft through Settings Pop Out and Dock, and the saved values reopened in stock egui. Settings produced no capture or PNG effects. [Checkpoint](../CHECKPOINTS.md#g18-p113-screenshot-settings)
