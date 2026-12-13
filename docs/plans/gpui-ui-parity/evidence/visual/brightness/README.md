# Brightness evidence

## Stock Refresh, draft and Cancel

December 13, 2026, explicit egui on stable launcher SHA-256 `689F56F2A8552A8864EDB01438B135980BD7F0F78C9AFBE94CDB83326ABB2D88`. Computer Use targeted `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. The disposable 1516 × 937 dark launcher enabled only Brightness and had both Paste Sequence shortcuts unset.

Bare `bright` showed the edit route and usage. Down and Return opened the retained Brightness dialog. The adjustable monitor reported level 38 on this host. Refresh monitors completed with the same readback. Moving the Level control changed only the draft to 50. Cancel and exact Search reopen restored level 38. No Set or direct brightness command ran. [Stock monitor controls](egui/p310-brightness-egui-monitor.jpg)

## Paired Windows Refresh, draft and Cancel

Both frontends ran from stable SHA-256 `7E2153F365E4414AB059FE04DA75F0C3051DA25A64B5AFD3D692073339E83E44` with matched disposable Brightness profiles and the 1516 × 937 dark demo geometry. Bare `bright` exposed the same edit/usage rows and opened the attached dialog. Both resolved the connected adjustable monitor and read Level 38. Refresh retained the readback. Local Level moved to 50 in both presenters, then Cancel and reopen read Level 38 again. GPUI title Close returned typing focus to Search. Both owned launcher instances and brightness helpers exited. No owned output was created.

No real Set or direct brightness command was invoked. Exact target writes, stale refusal and unknown completion are covered by fake service tests. GPUI monitor and Level control styling, title placement, native rehost, Settings cross-focus and remaining hardware cases are open.

- Readback · [egui](egui/p310-brightness-egui-paired-readback.jpg) · [GPUI](gpui/p310-brightness-gpui-paired-readback.jpg)
- Edited draft · [egui](egui/p310-brightness-egui-paired-draft.jpg) · [GPUI](gpui/p310-brightness-gpui-paired-draft.jpg)
