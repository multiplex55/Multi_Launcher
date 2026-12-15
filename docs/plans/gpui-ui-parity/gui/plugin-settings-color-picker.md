# Color Picker Plugin Settings

G18 owns `plugin-settings-color-picker` in the common Settings host. Feature effects stay with the existing runtime owner.

| Criterion | Source-backed behavior |
| --- | --- |
| COLOR-PICKER-SETTINGS-01 | Preserve the sRGBA swatch, exact channels and configured default. Editing applies current color live and updates the Settings draft. Acquisition and Copy are separate actions. Cancel resets the draft without a distinct provider rollback. |

Select `settings_keep_existing_rgba_shape_and_color32_channel_behavior` and `default_and_typed_color_queries_preserve_existing_three_results`. Use a synthetic color.

GPUI Settings Search now opens the retained sRGBA swatch and exact channel controls. Windows verified draft rehosting through Pop Out and Dock, checked Save, persisted reopen, and stock Cancel semantics. The scoped writer preserves exact translucent channels and unrelated plugin settings. The earlier Kit palette and HSLA popup was replaced by the normal color popup below. [Matched evidence](../evidence/visual/screen-color/README.md#gpui-color-picker-settings)

### GPUI normal color popup

The default color swatch now exposes saturation/value, hue and opacity in the normal color popup. The checked settings owner retains exact sRGBA through host changes and Save. Paired Windows verified opaque RGB agreement, swatch focus, native popup, dismissal and Cancel. [Evidence](../evidence/visual/screen-color/README.md#paired-normal-settings-popup)

### Editable popup channels

The [paired Windows replay](../VALIDATION_LOG.md#p014-color-picker-popup-channels) and [captures](../evidence/visual/screen-color/README.md#p014-color-picker-popup-channels) cover U8 and Linear edits, Escape from a focused channel, matching opaque Save and format sharing with attached and native Trail popups. GPUI also verified that Discard restored the saved outer channel. Screen keeps its straight sRGBA storage and separate outer fields. Trail retains its signed-alpha and Copy behavior. Screen Additive blending, stock translucent channel handling, shared color cache and full visual and accessibility acceptance remain open.

### Copy color values

The [paired Windows checks](../VALIDATION_LOG.md#p014-color-picker-popup-copy) and [captures](../evidence/visual/screen-color/README.md#p014-color-picker-popup-copy) show Copy after U8 and before Red in compact attached and native Settings. GPUI verified Shift+Tab focus. The compact GPUI row wraps where stock stays horizontal. The shared Copy action checks the current popup, draft and Settings host and rechecks authority after clipboard acquisition. A fake backend verified exact four-channel output, including zero alpha. Live publication and stock keyboard focus order remain open.
