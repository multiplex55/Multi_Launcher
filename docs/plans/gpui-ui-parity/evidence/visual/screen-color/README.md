# Screen Color Search comparison

The stock and GPUI launchers used the same configured RGBA value `[40, 80, 120, 255]` at 1516 × 937. Both exposed `#285078`, `rgb(40, 80, 120)`, and `hsl(210, 50%, 31%)` in Hex, RGB, HSL order. GPUI also returned the same rows from `color #285078` and exposed the stock Pick Screen Color row from `color pick`. The owned fixtures exited 0. [Stock Search](egui/configured-results.jpg) · [GPUI Search](gpui/configured-results.jpg)

The replay inspected Search without activating the frozen screen capture or clipboard publication. Those effects need an isolated display and clipboard. [Validation](../../../VALIDATION_LOG.md#g18-p115-gpui-screen-color-picker)

## Stock Color Picker Settings

Settings Search `color picker` found Color picker selected color and moved focus to the swatch. The stock popup exposed U8 R/G/B/A, a saturation/value plane, hue and alpha, and Normal/Additive blending. A palette edit changed live Search from `#285078` to `#7f97ba`. After Cancel the live value remained while `settings.json` kept `[40, 80, 120, 255]`. The owned fixture exited 0. [Stock swatch](egui/settings-srgba.jpg)

## GPUI Color Picker Settings

The matched Settings Search opened the swatch and four exact sRGBA channels. An unsaved red value of 72 reached the native Settings window. Green 100 then returned with it through Dock. Save persisted `[72, 100, 120, 255]` and Search reopened as `#486478`. A Kit palette choice changed live Search to `#f87171`; Cancel preserved that live value and left the saved array intact. [Docked channels](gpui/settings-srgba.jpg) · [Kit popup](gpui/settings-picker.jpg)

The Kit popup uses Palette and HSLA tabs with a hex field. Stock uses a saturation/value plane, hue and alpha bars, numeric mode selection, a copy control, and Normal/Additive blending. The stock-only controls remain open for full visual and behavioral acceptance.

## Paired normal Settings popup

Artifact SHA-256 `39110FAC5049B807C79892373E7CB58AE3E7484890670B53162BAD3F7C1B55B6` was used for both explicit frontends. Starting from [40, 80, 120, 255], matched hue and saturation/value positions produced exactly [133, 164, 94, 255]. GPUI midpoint alpha left RGB intact and saved [133, 164, 94, 127]. Stock uses premultiplied channel reporting and produced different translucent RGB. Both Settings hosts retained the current color, and Cancel preserved the prior saved configuration while Search kept the latest live preview. Later checks cover [Copy](#p014-color-picker-popup-copy) and [a single translucent Alpha edit](#p014-color-picker-normal-popup-alpha). Exact pointer scrubbing remains open.

- Stock [Initial popup](egui/p115-pop-egui-initial.jpg) · [Matched opaque edit](egui/p115-pop-egui-opaque-edit.jpg) · [Native Settings](egui/p115-pop-egui-native.jpg) · [Opacity](egui/p115-pop-egui-alpha.jpg) · [Live Search after Cancel](egui/p115-pop-egui-live-after-cancel.jpg)
- GPUI [Initial popup](gpui/p115-pop-gpui-initial.jpg) · [Matched opaque edit](gpui/p115-pop-gpui-opaque-edit.jpg) · [Native Settings](gpui/p115-pop-gpui-native.jpg) · [Opacity](gpui/p115-pop-gpui-alpha.jpg) · [Live Search after Cancel](gpui/p115-pop-gpui-live-after-cancel.jpg)

## P014 Color Picker popup channels

The [paired receipt](../../../VALIDATION_LOG.md#p014-color-picker-popup-channels) identifies the shared launcher and matched dark profiles. The `F` control denotes Linear values.

| Popup | Stock egui | GPUI |
| --- | --- | --- |
| Screen Color Picker, Linear | [Stock](egui/p014-settings-channels-linear.jpg) | [GPUI](gpui/p014-settings-channels-linear.jpg) |
| Attached Trail color | [Stock](egui/p014-settings-channels-shared-attached.jpg) | [GPUI](gpui/p014-settings-channels-shared-attached.jpg) |
| Native Trail color after Pop Out | [Stock](egui/p014-settings-channels-shared-native.jpg) | [GPUI](gpui/p014-settings-channels-shared-native.jpg) |

Both frontends carried Linear format from Screen to the attached and native Trail popups. The opaque Screen edits persisted `[255, 72, 0, 255]` in both profiles. GPUI also verified Discard after a subsequent edit.

## P014 Color Picker popup Copy

Both frontends displayed Copy between U8 and Red. In GPUI, Shift+Tab from Red focused Copy in both hosts. Stock keyboard focus order remains open. Escape dismissed both popups. The [validation receipt](../../../VALIDATION_LOG.md#p014-color-picker-popup-copy) distinguishes native focus checks from fake-backend output tests.

| Settings presentation and outer size | Stock egui | GPUI |
| --- | --- | --- |
| Compact attached, 402 × 252 | [Horizontal row](egui/p014-settings-channels-copy.jpg) | [Wrapped row](gpui/p014-settings-channels-copy.jpg) |
| Native, 642 × 392 | [Copy glyph](egui/p014-settings-channels-copy-native.jpg) | [Copy focus](gpui/p014-settings-channels-copy-native.jpg) |

The live clipboard was untouched. Compact layout, stock focus order and live publication remain open.

## P014 Color Picker Normal popup alpha

The [validation receipt](../../../VALIDATION_LOG.md#p014-color-picker-normal-popup-alpha) records the matched profiles, launcher and focused tests. Replacing just the first digit of U8 Alpha changed 255 to 155. GPUI retained the four draft bytes across Pop Out.

| Stage | Stock egui | GPUI |
| --- | --- | --- |
| Alpha edit | [Popup](egui/p014-settings-alpha-popup.jpg) | [Popup and outer fields](gpui/p014-settings-alpha-popup.jpg) |
| Live Search before Save | [#992c0f](egui/p014-settings-alpha-live.jpg) | [#992c0f](gpui/p014-settings-alpha-live.jpg) |
| Refreshed Search after Save | [#5d1b09](egui/p014-settings-alpha-reloaded.jpg) | [#5d1b09](gpui/p014-settings-alpha-reloaded.jpg) |

Stock used native main Settings Save and GPUI used scoped Save. Both files retained `[153, 44, 15, 155]`. Reapplying those bytes as unmultiplied RGBA produced RGB `[93, 27, 9]` in the provider. Exact pointer scrubbing and shared cache behavior remain open.

## P014 Color Picker Additive blending

The [validation receipt](../../../VALIDATION_LOG.md#p014-color-picker-additive-blending) records the launcher, fixtures and exact saved bytes. Starting from `[255, 72, 0, 255]`, the first Additive selection displayed transparent black in Normal mode while live Search retained the colored RGB. The native popup then used opaque black to show the difference between the two modes.

| Stage | Stock egui | GPUI |
| --- | --- | --- |
| First Additive selection | [Normal, transparent black](egui/p014-settings-additive-cold.jpg) | [Normal, transparent black](gpui/p014-settings-additive-cold.jpg) |
| Live Search | [#ff4800](egui/p014-settings-additive-live.jpg) | [#ff4800](gpui/p014-settings-additive-live.jpg) |
| Refreshed Search after Save | [#000000](egui/p014-settings-additive-reloaded.jpg) | [#000000](gpui/p014-settings-additive-reloaded.jpg) |
| Additive on opaque black | [RGB only](egui/p014-settings-additive-black.jpg) | [RGB only](gpui/p014-settings-additive-black.jpg) |
| Return to Normal | [Alpha 255 and opacity](egui/p014-settings-additive-normal.jpg) | [Alpha 255 and opacity](gpui/p014-settings-additive-normal.jpg) |
