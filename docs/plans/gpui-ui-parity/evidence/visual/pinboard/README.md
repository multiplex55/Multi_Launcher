# Screenshot Pins visual evidence

## Paired static Capture entry and retained empty list

Explicit egui and GPUI on stable launcher `F9BBAD521B9E98C68814C772D03333AAD8D61EF01B2F4685BEF91CEC0408042A` used matched disposable settings with both Paste Sequence shortcuts unset. Exact `pinboard capture` displayed Capture Screenshot Pin and its stock region-selection description. `pinboard list` still displayed the empty state and disabled Recover All and Close All in both modes. Escape closed the list. No region capture ran. The system still needs an isolated synthetic display with an addressable selector to exercise the actual pin window and populated list. [Stock Capture](egui/p216-pin-capture-stock-static.jpg) · [GPUI Capture](gpui/p216-pin-capture-gpui-static.jpg) · [Stock list](egui/p216-pin-list-stock-static.jpg) · [GPUI list](gpui/p216-pin-list-gpui-static.jpg)

## Paired empty list and dismissal

December 13, 2026. Stable SHA-256 `75D978C6BE2A43D110C3F2E77927C4E6CAD207A166CE10D1EF42DBFA857497A4`. The [stock list](egui/p216-pinboard-egui-empty.jpg) and [GPUI list](gpui/p216-pinboard-gpui-empty.jpg) show the same keyboard hint, disabled Recover All and Close All, and no open pins. Escape and title Close preserved the current Search in both frontends. [GPUI resized list](gpui/p216-pinboard-gpui-resized.jpg) kept its usable content. Stock additionally has collapse and capture routes. Those and populated pin controls remain open in GPUI. [Validation](../../../VALIDATION_LOG.md#p216-screenshot-pins-empty-list)
