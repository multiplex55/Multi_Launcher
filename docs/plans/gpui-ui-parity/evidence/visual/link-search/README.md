# Standalone Links Search visual evidence

## Stock local Note reference

Explicit egui on stable launcher `CC61CCCD6FF154D805522486382394B734A8AA627AC5685CFEEBE4CACAEF4E8B` used a disposable Notes directory and profile with both Paste Sequence shortcuts unset. Bare `link` showed its usage result. The synthetic Note’s missing anchor returned the broken-link row. The validated `link link://note/parity-link-note#method` row opened the exact **Parity Link Note** with the Method heading and fixture body. Closing the view and launcher preserved the canonical file SHA-256 `1F83020C67D8C3DC2C352F73EB3FBC9DDEE16E67B0E6804ECFCC96481CCFCEEB`. [Stock usage](egui/p219-links-egui-usage.jpg) · [Broken anchor](egui/p219-links-egui-broken.jpg) · [Valid local row](egui/p219-links-egui-local.jpg) · [Local Note](egui/p219-links-egui-note.jpg)

## Paired Windows with only Links enabled

December 13, 2026, stable launcher SHA-256 `76EE8AFD342B5C06AD4F19C26682D2289EC412FEFBEC8851506930F24ECA826B` from `bf4ff670` plus the Link changes committed with this record. Both modes used the 1516 × 937 dark launcher and the same initial settings bytes, with only Links enabled, Note presentation attached and both Paste Sequence shortcuts unset. Each mode had its own disposable Note directory. The Computer Use application was `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`.

Both frontends showed the usage and missing-anchor rows, then opened the exact synthetic Note after Down and Return on the validated local anchor. The attached views showed the same title, Method heading and fixture body. Both files retained their original SHA-256 `1F83020C67D8C3DC2C352F73EB3FBC9DDEE16E67B0E6804ECFCC96481CCFCEEB` after normal close. Stock showed an Opened note toast. GPUI opened the attached editor without that toast. Toast parity and standalone Todo links remain open.

| State | egui | GPUI |
| --- | --- | --- |
| Usage | [Capture](egui/p219-links-egui-linked-usage.jpg) | [Capture](gpui/p219-links-gpui-linked-usage.jpg) |
| Missing anchor | [Capture](egui/p219-links-egui-linked-broken.jpg) | [Capture](gpui/p219-links-gpui-linked-broken.jpg) |
| Local result | [Capture](egui/p219-links-egui-linked-local.jpg) | [Capture](gpui/p219-links-gpui-linked-local.jpg) |
| Attached Note | [Capture](egui/p219-links-egui-linked-note.jpg) | [Capture](gpui/p219-links-gpui-linked-note.jpg) |
