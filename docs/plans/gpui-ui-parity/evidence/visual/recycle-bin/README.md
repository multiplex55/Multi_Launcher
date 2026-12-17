# Recycle Bin Search and confirmation

## Stock Windows reference

December 13, 2026, explicit egui on stable launcher SHA-256 `D11B593F0DDD36ECDFBBAB3F1820AFCA3FD463C0FDFD304BB845BD9130954BED`. The Computer Use application was `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. The disposable profile enabled the Recycle Bin plugin and destructive confirmation, with both Paste Sequence shortcuts unset. The dark launcher measured 1516 × 937 physical pixels.

Bare `rec` yielded a single Clean Recycle Bin row. Moving to that row and pressing Return opened the 340-pixel-wide centered Confirm destructive action prompt, with Empty recycle bin, Triggered by enter, This action cannot be undone, and Confirm followed by Cancel. Cancel dismissed the prompt and kept the result. The Confirm control remained untouched. The shared Windows Recycle Bin was left alone. [Search](egui/p221-recycle-egui-search.jpg) · [Confirmation](egui/p221-recycle-egui-confirm.jpg)

## Paired Windows review and dismissal

December 13, 2026, stable launcher SHA-256 `FD2F26902959DBB1D4EFA76BF3C25050CE073E48866D2017F05B7DDC43FA85F9` from `ed19e993` and the Recycle Bin changes committed with this record. Both frontends used the same initial settings bytes, with Recycle Bin enabled, destructive confirmation on and both Paste Sequence shortcuts unset. Both 1516 × 937 dark launcher captures used the same Windows display and application identity above.

Both frontends showed the exact Search row and centered warning with the source label and the same button order. Cancel dismissed the review and kept the result. GPUI also dismissed a click-opened review on Escape, restored Search focus and kept `rec` and its selected row. Stock parked its launcher after Escape. Computer Use could no longer read the review, including after a second stock invocation. Exact stock Escape lifetime and focus parity remain open. The shared Windows Recycle Bin was left alone throughout.

| State | egui | GPUI |
| --- | --- | --- |
| Search | [Capture](egui/p221-recycle-egui-paired-search.jpg) | [Capture](gpui/p221-recycle-gpui-paired-search.jpg) |
| Confirmation | [Capture](egui/p221-recycle-egui-paired-review.jpg) | [Capture](gpui/p221-recycle-gpui-paired-review.jpg) |
| After Escape | Launcher parked | [Capture](gpui/p221-recycle-gpui-paired-dismissed.jpg) |
