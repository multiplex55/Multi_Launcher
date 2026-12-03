# Screen Color Search comparison

The stock and GPUI launchers used the same configured RGBA value `[40, 80, 120, 255]` at 1516 × 937. Both exposed `#285078`, `rgb(40, 80, 120)`, and `hsl(210, 50%, 31%)` in Hex, RGB, HSL order. GPUI also returned the same rows from `color #285078` and exposed the stock Pick Screen Color row from `color pick`. The owned fixtures exited 0. [Stock Search](egui/configured-results.jpg) · [GPUI Search](gpui/configured-results.jpg)

The replay inspected Search without activating the frozen screen capture or clipboard publication. Those effects need an isolated display and clipboard. [Validation](../../../VALIDATION_LOG.md#g18-p115-gpui-screen-color-picker)
