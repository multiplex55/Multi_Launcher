# Date & Time Studio evidence

## Stock Between and optional local times

December 13, 2026, explicit egui on stable launcher SHA-256 `4717C21679D663405CF0949E153F48CCAC891369CA65F0585016BB877EDC52AE`. Computer Use targeted `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. The 1516 × 937 dark launcher used a disposable profile with only Date Arithmetic enabled and both Paste Sequence shortcuts unset.

`date studio` published Open Date & Time Studio. Down and Return opened Between. Start `2024-01-10` and End `2024-01-13` gave `3 days · 0.428571 weeks` and `Calendar span: 0 complete clipped months, then 3d 00:00:0s`. [Date-only result](egui/p306-date-egui-between.jpg)

Include local times exposed Start and End time. Start `2024-01-10 08:30:00` and End `2024-01-09 07:00:00` gave `-1.0625 days · -0.151786 weeks` and `Calendar span: −0 complete clipped months, then 1d 01:30:0s`. End time `27:00:00` produced `End time: Use HH:MM or HH:MM:SS[.fraction].` and replaced the result. Correcting it to `07:00:00` restored the exact signed result. Close and reopen retained both dates, both times and the result. The owned output directory stayed empty. No Copy or Calendar action ran. [Signed result](egui/p306-date-egui-signed-time.jpg) · [Invalid time](egui/p306-date-egui-invalid-time.jpg)

## Paired Windows Between

Both frontends ran on December 13, 2026 from the stable artifact SHA-256 `901C8AB39B8F5DD34E5A64CB0C4E7AE37FE1CE43A6F957F1CC92DD0C89DCAE12` with matched disposable Date Arithmetic profiles, the 1516 × 937 dark launcher and both Paste Sequence shortcuts unset. The exact `!id:date:studio` filter hid the opener. An unrelated exclusion preserved it and Down and Return opened Between. GPUI Start date received focus immediately.

Both frontends returned the stock three-day difference, signed local-time result, exact invalid End time field diagnostic and recovered output after correction. Title Close and bare `date studio` reopened the same dates, optional times, result and original frozen reference. GPUI returned typing focus to Search after title Close, and Escape closed the reopened attached editor. Both owned output folders remained empty.

The GPUI Between layout has its own title position and density. Stock includes tabs, chooser rows, fine-grained time controls, Refresh now and Copy. Other modes, full pickers, Refresh now, effects, native rehosting and compact/resize replay remain open.

- between · [egui](egui/p306-date-egui-paired-between.jpg) · [GPUI](gpui/p306-date-gpui-paired-between.jpg)
- signed · [egui](egui/p306-date-egui-paired-signed.jpg) · [GPUI](gpui/p306-date-gpui-paired-signed.jpg)
- invalid · [egui](egui/p306-date-egui-paired-invalid.jpg) · [GPUI](gpui/p306-date-gpui-paired-invalid.jpg)
