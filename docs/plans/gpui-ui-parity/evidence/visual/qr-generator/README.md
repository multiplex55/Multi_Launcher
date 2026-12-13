# QR Generator visual evidence

## Stock Search preview and fresh draft

Explicit egui on stable launcher `CC61CCCD6FF154D805522486382394B734A8AA627AC5685CFEEBE4CACAEF4E8B` used a disposable QR profile with both Paste Sequence shortcuts unset. `qr  β` opened QR Generator with the leading separator retained as part of the payload, showing 2 characters and 3 UTF-8 bytes. The Medium preview and Save PNG were visible. Close and bare `qr` reopened with 0 characters and 0 bytes, an empty preview and Save PNG disabled. [Stock preview](egui/p218-qr-egui-preflight-preview.jpg) · [Stock empty state](egui/p218-qr-egui-preflight-empty.jpg)

## Paired Windows preview and Close

December 13, 2026, stable launcher SHA-256 `D11B593F0DDD36ECDFBBAB3F1820AFCA3FD463C0FDFD304BB845BD9130954BED` from the `a08c4107` checkpoint plus the QR changes committed with this record. The Computer Use application was `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. Both attached frames used matched 1516 × 937 captures on the same Windows display and dark settings, with separate disposable profiles. Both Search entry routes opened, the literal route showed 2 characters and 3 UTF-8 bytes, and Advanced High updated the preview. The bare route opened fresh with 0 characters, 0 UTF-8 bytes and disabled Save PNG. GPUI title Close restored focus to Search.

| State | egui | GPUI |
| --- | --- | --- |
| Initial literal preview | [Capture](egui/p219-qr-egui-repaired-default.jpg) | [Capture](gpui/p219-qr-gpui-repaired-default.jpg) |
| High correction | [Capture](egui/p219-qr-egui-repaired-high.jpg) | [Capture](gpui/p219-qr-gpui-repaired-high.jpg) |
| Bare reopen | [Capture](egui/p219-qr-egui-repaired-empty.jpg) | [Capture](gpui/p219-qr-gpui-repaired-empty.jpg) |

The captures show a centered title, compact Advanced disclosure and matched correction order. Frame position, text density, image scaling, clipboard and Pop Out controls, and the stock footer Close remain open.

## PNG chooser

An earlier candidate wrote the stock 232 × 232 `Final QR.PNG` with SHA-256 `94A6FC0297C1010CBA8AB134FCCE04BC96499024DFC155F77B993C54E8EBC42F`. Stock Cancel dismissed its chooser. On GPUI, Save PNG opened the expected parented Save As window. The controller could observe its filename, Save and Cancel controls through the launcher, but it could not activate the child or deliver input to those controls. GPUI native write and Cancel stay open. Focused tests used the actual PNG writer with an owned temporary path and exercised accepted, canceled, stale and invalid requests. [Validation](../../../VALIDATION_LOG.md#p217-qr-search-preview-and-checked-png)

## Paired native PNG Save and Cancel

December 13, 2026, stable launcher SHA-256 `8900FCF1697F84A5AF766651EA57703274CDB118649C2DD75BBA9E64D2ABC542` with matched disposable QR profiles and the same process-backed Computer Use identity. `qr  β` showed 2 characters and 3 UTF-8 bytes. Both frontends selected High correction. Keyboard entry into the already-focused filename field accepted the exact owned uppercase-extension PNG paths. GPUI Save As was parented; stock Save As was separately addressable. Both reported Saved QR PNG. Each High file was 232 × 232, 2,265 bytes and SHA-256 `94A6FC0297C1010CBA8AB134FCCE04BC96499024DFC155F77B993C54E8EBC42F`.

Escape dismissed another save chooser in both modes without an additional output. Stock also produced a separate Medium result during the setup pass. The original GUI and clipboard/rehosting criteria remain open. [Stock saved High](egui/p217-qr-egui-native-png-saved.jpg) · [GPUI saved High](gpui/p217-qr-gpui-native-png-saved.jpg)
