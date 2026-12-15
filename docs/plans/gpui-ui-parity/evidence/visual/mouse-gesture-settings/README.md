# Mouse Gesture Settings visual reference

Stock egui on Windows, November 29, 2026. The launcher measured 1516 × 937 physical pixels in the dark theme. The attached settings frame measured approximately 520 × 480. Display scale was not recorded independently. The executable SHA-256 was `8FC8F568C35F3E04871E6CC067ACC67F1C62D37FEBB83D4ED0C3B8D67550B265`. The copied executable predates the GPUI recorder canvas.

Opened through Search `mg settings` on a disposable profile with one empty gesture, no ignored titles and both Paste Sequence shortcuts unset. The body scrolls independently of the Reload, Save, Close and Pop Out footer. The screenshots show the initial clean state and the lower sections after dragging the scrollbar.

- [Stock settings top](egui/settings-attached.jpg)
- [Stock settings lower sections](egui/settings-attached-lower.jpg)

The GPUI candidate SHA-256 `79B2BF949511B58A68D1AC1B1B466F2D40D651B7EDBB403EFEDABCE1949E7B8D` used the same 1516 × 937 launcher size and dark theme, with Windows accessibility active. Search `MG SETTINGS` opened the attached form. The checkbox was visibly checked after Save and after native Reload from an unsaved change. The native popup was 522 × 512 including frame chrome. Dock restored the 520 × 480 attached form. The launcher keeps Search above the workspace, so the attached frame starts lower than in egui.

- [GPUI attached after Dock](gpui/settings-docked.jpg)
- [GPUI native after Reload](gpui/settings-native-reloaded.jpg)

The common Settings shortcut, lower-section comparison and visibility and focus edge cases remain open.

## Numeric control baseline

The December 10 pair used stable launcher SHA-256 `F91E01036C81E12265E2F25175C0E78F7C7BB1A2B10F268E1A099D31C6DC1BEF` and settings SHA-256 `C8E732FCAEB6C88EE9F0B314B8A851BD1FB43B46899DC181E9710B6D891F71AF`. Both Paste Sequences shortcuts were unset. The dark attached hosts measured 520 × 480.

- Stock puts 40 × 28 numeric controls directly after their labels. The timing controls respond to drag. [Initial](egui/dec10-gesture-numeric-egui-default.jpg) [Dragged](egui/dec10-gesture-numeric-egui-dragged.jpg)
- A click selects the whole stock value for typing. Return commits 6.5 for Trail width and clamps 999 to Trail refresh 250 and 1 to Recognition 4. Save persisted all three values in the isolated settings file. [Selected value](egui/dec10-gesture-numeric-egui-edit.jpg) [Clamped](egui/dec10-gesture-numeric-egui-clamped.jpg) [Saved](egui/dec10-gesture-numeric-egui-saved.jpg)
- GPUI displayed wider plain fields. Dragging Trail refresh left the value at 16. [Initial](gpui/dec10-gesture-numeric-gpui-baseline.jpg) [After drag](gpui/dec10-gesture-numeric-gpui-drag-baseline.jpg)

The grouped build SHA-256 `F8952497F605A4F7E96371551844612247BC7D66C20C443FB1A6EB201183C5B6` retained identical 520 × 480 attached sizes. GPUI reproduced the stock timing drags (16 to 35 and 40 to 60), accepted fractional width and adjusted it immediately after Return, restored 6.5 after empty input, and persisted the same 6.5 / 250 / 4 as stock. Reload reversed a later unsaved width change. Pop Out and Dock kept all three values. The attached frame still used legacy placement and typography, so geometry reconciliation remains open.

- Initial [egui](egui/dec10-gesture-candidate-egui-default.jpg) [GPUI](gpui/dec10-gesture-candidate-gpui-default.jpg)
- Typed limits [egui](egui/dec10-gesture-candidate-egui-clamped.jpg) [GPUI](gpui/dec10-gesture-candidate-gpui-clamped.jpg)
- GPUI [immediate same-field drag](gpui/dec10-gesture-candidate-gpui-enter-drag.jpg), [timing drags](gpui/dec10-gesture-candidate-gpui-dragged.jpg), [save](gpui/dec10-gesture-candidate-gpui-saved.jpg), [reload](gpui/dec10-gesture-candidate-gpui-reload.jpg), [Pop Out](gpui/dec10-gesture-candidate-gpui-native.jpg) and [Dock](gpui/dec10-gesture-candidate-gpui-docked.jpg)

## Matched attached frame and keyboard focus

Windows launcher SHA-256 `EA6F19C9536A9E0E47BF69C8488B49625BEB0DBB5CA436AFF0CF062D3E46C528` matched the stock attached 520 × 480 frame at x17, y47. Both used the same fixture and display as the numeric pair. The width and timer controls rendered at 40 × 28, with the timer controls about 12 px farther left in GPUI. The stock Trail color swatch and GPUI swatch plus hex field remain distinct.

GPUI verified collapsing, dragging the collapsed title, expanding it with Space, resizing, wheel scrolling with the footer pinned, Pop Out/Dock with scroll and frame retained, and Close through the title button. Physical gesture release and hidden-launcher execution remain open.

- Default frame [egui](egui/dec10-gesture-aligned-egui-default.jpg) [GPUI](gpui/dec10-gesture-aligned-gpui-default.jpg)
- Collapsed [egui](egui/dec10-gesture-aligned-egui-collapsed.jpg) [GPUI](gpui/dec10-gesture-aligned-gpui-collapsed.jpg) [GPUI moved](gpui/dec10-gesture-aligned-gpui-collapsed-moved.jpg)
- GPUI [resized and scrolled](gpui/dec10-gesture-aligned-gpui-resized-scrolled.jpg), [native](gpui/dec10-gesture-aligned-gpui-native.jpg) and [Dock](gpui/dec10-gesture-aligned-gpui-docked.jpg)
- Empty input recovery [egui](egui/dec10-gesture-candidate-egui-invalid.jpg) [GPUI](gpui/dec10-gesture-candidate-gpui-invalid.jpg)

## P018 Trail color popup

The December 15 Windows pair used the stable launcher at SHA-256 `3618C51256D28E44070D927CE8B645AFECDE06FC95026D3E6194EDDFC0AEBE57` and matching disposable settings. Both dark clients measured 1516 × 937 on the same display. Display scale was not recorded independently. The [validation receipt](../../../VALIDATION_LOG.md#p018-mouse-gesture-trail-color-swatch) records fixture isolation, gestures, Save/Reload and process cleanup.

| State | Stock egui | GPUI |
| --- | --- | --- |
| Initial U8 display `[251, 72, 24, 128]` for stored `[252, 72, 24, 128]` | [Popup](egui/p018-trail-popup.jpg) | [Popup](gpui/p018-trail-popup.jpg) |
| Translucent selection displaying `[123, 12, 12, 126]` | [Selection](egui/p018-trail-translucent.jpg) | [Selection](gpui/p018-trail-translucent.jpg) |
| Reopened in the native settings host | [Pop Out](egui/p018-trail-native.jpg) | [Pop Out](gpui/p018-trail-native.jpg) |

Both frontends persisted `[124, 13, 13, 126]`. GPUI shows the stored bytes as `#7C0D0D7E` beside the swatch. Popup vertical placement and indicator sizes differ.

## P018 Trail color numeric channels

The December 15 Windows pair used the stable launcher at SHA-256 `EC974293E80F6C0966DC17BD7359CC9188F777CA30A680A20BD95C0528C9AAD6` with matching disposable settings and dark 1516 × 937 clients. The [validation receipt](../../../VALIDATION_LOG.md#p018-trail-color-numeric-channels) records the focused Escape correction, exact edits and native scrub.

| State | Stock egui | GPUI |
| --- | --- | --- |
| Linear (F) channels for the translucent seed | [Linear](egui/p018-trail-channels-linear.jpg) | [Linear](gpui/p018-trail-channels-linear.jpg) |
| Gamma byte (U8) channels | [U8](egui/p018-trail-channels-u8.jpg) | [U8](gpui/p018-trail-channels-u8.jpg) |

Both frontends saved and reloaded `[251, 72, 0, 255]` after setting Linear alpha to 1 and U8 blue to 0. GPUI retains the format within this editor. Stock shares the format across styles.

## P018 Trail color Additive blending

The December 15 Windows pair used stable launcher SHA-256 `621392DFD3D78CD7AA84A07B329EB0AE8E54CA6252CCC19F0F31DFFFE1EE2263` with matching disposable settings and dark 1516 × 937 clients. The [validation receipt](../../../VALIDATION_LOG.md#p018-trail-color-additive-blending) records the color history, saved bytes and Reload check.

| State after selecting Additive | Stock egui | GPUI |
| --- | --- | --- |
| Opaque seed projects to Normal with all four U8 channels zero | [Opaque seed](egui/p018-trail-additive.jpg) | [Opaque seed](gpui/p018-trail-additive.jpg) |
| Black retains Additive with the alpha field and slider hidden | [Black](egui/p018-trail-additive-black.jpg) | [Black](gpui/p018-trail-additive-black.jpg) |

Both saves retained `[251, 72, 0, 0]` from the opaque seed. On black, switching to Normal restored both alpha controls and alpha 255. Popup dimensions, compact layout, IME and full visual acceptance remain open.

## P018 Trail color Copy

The December 15 Windows pair used stable launcher SHA-256 `0051C5A609B5F33396885D5DE0721EB4C8E8BEE8DF4B4A5FBF5E60F91726CB98` with matching disposable settings and dark 1516 × 937 clients. Both [stock egui](egui/p018-trail-copy.jpg) and [GPUI](gpui/p018-trail-copy.jpg) show the Copy glyph beside the format toggle.

GPUI exposed `Copy color values` to Windows UI Automation. Shift+Tab from Red focused Copy, and Escape dismissed the popup. Stock Tab after a pointer toggle reached File. The [validation receipt](../../../VALIDATION_LOG.md#p018-trail-color-copy) separates fake clipboard output tests from the Windows visibility and focus checks. Copy was never activated during native replay. Live publication and keyboard equivalence remain open.

## P018 Mouse Gesture Settings Search

The [December 15 paired replay](../../../VALIDATION_LOG.md#p018-mouse-gesture-settings-search) used the same locked launcher and separate disposable profiles on dark 1516 × 937 clients. Both retained the unsaved main Settings draft.

| Search and destination | Stock egui | GPUI |
| --- | --- | --- |
| `trail color` → attached swatch, picker closed | [Stock](egui/p018-trail-settings-search-swatch.jpg) | [GPUI](gpui/p018-trail-settings-search-swatch.jpg) |
| `ignored window` → expanded form, ignored-title input | [Stock](egui/p018-trail-settings-search-ignore.jpg) | [GPUI](gpui/p018-trail-settings-search-ignore.jpg) |
| `wheel cycle gate` → closed native trigger | [Stock](egui/p018-trail-settings-search-native-menu.jpg) | [GPUI](gpui/p018-trail-settings-search-native-menu.jpg) |
| `recognition interval` → native Settings to the existing native editor, value 40 | [Stock](egui/p018-trail-settings-search-native-number.jpg) | [GPUI](gpui/p018-trail-settings-search-native-number.jpg) |

GPUI expanded a collapsed destination automatically. Stock required manual expansion. The GPUI wheel focus ring is visible here. Stock showed the ring in the launcher composite, which the isolated native capture may omit. These images document selected focus states. UI Automation announcements and full visual acceptance remain open.

## P018 Mouse Gestures Plugin Settings opener

The [paired receipt](../../../VALIDATION_LOG.md#p018-mouse-gestures-plugin-settings-opener) identifies the stable executable and docked fixtures. Stock nests `mouse_gestures settings` under Plugin Settings. GPUI uses a peer disclosure before Notes, consistent with the other plugin sections in its Main Settings panel.

| Dedicated editor | Stock egui | GPUI |
| --- | --- | --- |
| Attached | [Stock](egui/p018-trail-plugin-opener-attached.jpg) | [GPUI](gpui/p018-trail-plugin-opener-attached.jpg) |
| Native | [Stock](egui/p018-trail-plugin-opener-native.jpg) | [GPUI](gpui/p018-trail-plugin-opener-native.jpg) |

The native windows overlap. The stock image shows the retained Settings draft and part of the raised editor. The GPUI capture favors the destination editor. Stock Settings showed Hotkeys during handoff and restored its previous scroll position on regaining the foreground. The attached stock source kept its scroll position.
