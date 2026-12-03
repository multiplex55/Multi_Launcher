# Screen Color Search comparison

The stock and GPUI launchers used the same configured RGBA value `[40, 80, 120, 255]` at 1516 × 937. Both exposed `#285078`, `rgb(40, 80, 120)`, and `hsl(210, 50%, 31%)` in Hex, RGB, HSL order. GPUI also returned the same rows from `color #285078` and exposed the stock Pick Screen Color row from `color pick`. The owned fixtures exited 0. [Stock Search](egui/configured-results.jpg) · [GPUI Search](gpui/configured-results.jpg)

The replay inspected Search without activating the frozen screen capture or clipboard publication. Those effects need an isolated display and clipboard. [Validation](../../../VALIDATION_LOG.md#g18-p115-gpui-screen-color-picker)

## Stock Color Picker Settings

Settings Search `color picker` found Color picker selected color and moved focus to the swatch. The stock popup exposed U8 R/G/B/A, a saturation/value plane, hue and alpha, and Normal/Additive blending. A palette edit changed live Search from `#285078` to `#7f97ba`. After Cancel the live value remained while `settings.json` kept `[40, 80, 120, 255]`. The owned fixture exited 0. [Stock swatch](egui/settings-srgba.jpg)
