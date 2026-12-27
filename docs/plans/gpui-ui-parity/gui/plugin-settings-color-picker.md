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

The [paired Windows replay](../VALIDATION_LOG.md#p014-color-picker-popup-channels) and [captures](../evidence/visual/screen-color/README.md#p014-color-picker-popup-channels) cover U8 and Linear edits, Escape from a focused channel, matching opaque Save and format sharing with attached and native Trail popups. GPUI also verified that Discard restored the saved outer channel. The separate outer fields still edit the raw stored bytes. Trail retains its signed-alpha and Copy behavior.

### Copy color values

The [paired Windows checks](../VALIDATION_LOG.md#p014-color-picker-popup-copy) and [captures](../evidence/visual/screen-color/README.md#p014-color-picker-popup-copy) show Copy after U8 and before Red in compact attached and native Settings. GPUI verified Shift+Tab focus. The compact GPUI row wraps where stock stays horizontal. The shared Copy action checks the current popup, draft and Settings host and rechecks authority after clipboard acquisition. A fake backend verified exact four-channel output, including zero alpha. Live publication and stock keyboard focus order remain open.

### Normal alpha and live preview

A real popup edit supplies its premultiplied `Color32` directly to the live provider and writes that color’s four bytes to the draft. The next popup view reconstructs a color by interpreting those bytes as unmultiplied RGBA. Copy follows the displayed projection. Opening the popup or changing format leaves the draft untouched. An exact Save acknowledgement for the current draft reapplies the stored bytes through the ordinary provider settings path. Historical arrays keep the same interpretation and schema.

The [focused receipt](../VALIDATION_LOG.md#p014-color-picker-normal-popup-alpha) and [captures](../evidence/visual/screen-color/README.md#p014-color-picker-normal-popup-alpha) show both frontends reporting `#992c0f` live and `#5d1b09` after Save and refresh for stored `[153, 44, 15, 155]`. The two popup editors retain separate caches of 32 recent selections each. Shared cache behavior, exact pointer scrubbing and full visual and accessibility acceptance remain open.

### Additive blending

Screen and Trail share the checked Normal and Additive controls. Only a negative popup alpha selects Additive. Switching modes replaces the channel inputs and retires existing drag captures. Additive hides the popup Alpha field and opacity slider and copies three values. The outer Screen fields retain all four raw bytes.

A saved zero alpha carries no blending flag. A fresh editor reconstructs transparent black. An existing editor can retain signed alpha if the reconstructed color matches a cached selection. The [Windows receipt](../VALIDATION_LOG.md#p014-color-picker-additive-blending) and [captures](../evidence/visual/screen-color/README.md#p014-color-picker-additive-blending) show both frontends preserving `#ff4800` live, reloading `[255, 72, 0, 0]` as `#000000` and retaining Additive when selected on opaque black.

## Shared Screen and Gesture Trail hue

Paired Windows replay verified hue transfer while both colors stayed gray and exact RGB after saturation increased. GPUI retained hue through Dock and Pop Out. Cancel and Discard preserved the saved color arrays. [Evidence](../VALIDATION_LOG.md#g18-p115-screen-and-gesture-trail-shared-hue)
