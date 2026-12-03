# Color Picker Plugin Settings

G18 owns `plugin-settings-color-picker` in the common Settings host. Feature effects stay with the existing runtime owner.

| Criterion | Source-backed behavior |
| --- | --- |
| COLOR-PICKER-SETTINGS-01 | Preserve the sRGBA swatch, exact channels and configured default. Editing applies current color live and updates the Settings draft. Acquisition and Copy are separate actions. Cancel resets the draft without a distinct provider rollback. |

Select `settings_keep_existing_rgba_shape_and_color32_channel_behavior` and `default_and_typed_color_queries_preserve_existing_three_results`. Use a synthetic color.

GPUI Settings Search now opens the retained sRGBA swatch and exact channel controls. Windows verified draft rehosting through Pop Out and Dock, checked Save, persisted reopen, and stock Cancel semantics. The scoped writer preserves exact translucent channels and unrelated plugin settings. The Kit palette and HSLA popup has a distinct interaction model from stock. Native verification of stock-only color popup controls remains open. [Matched evidence](../evidence/visual/screen-color/README.md#gpui-color-picker-settings)
