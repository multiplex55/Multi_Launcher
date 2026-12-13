# Date & Time Studio evidence

## Stock Between and optional local times

December 13, 2026, explicit egui on stable launcher SHA-256 `4717C21679D663405CF0949E153F48CCAC891369CA65F0585016BB877EDC52AE`. Computer Use targeted `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. The 1516 × 937 dark launcher used a disposable profile with only Date Arithmetic enabled and both Paste Sequence shortcuts unset.

`date studio` published Open Date & Time Studio. Down and Return opened Between. Start `2024-01-10` and End `2024-01-13` gave `3 days · 0.428571 weeks` and `Calendar span: 0 complete clipped months, then 3d 00:00:0s`. [Date-only result](egui/p306-date-egui-between.jpg)

Include local times exposed Start and End time. Start `2024-01-10 08:30:00` and End `2024-01-09 07:00:00` gave `-1.0625 days · -0.151786 weeks` and `Calendar span: −0 complete clipped months, then 1d 01:30:0s`. End time `27:00:00` produced `End time: Use HH:MM or HH:MM:SS[.fraction].` and replaced the result. Correcting it to `07:00:00` restored the exact signed result. Close and reopen retained both dates, both times and the result. The owned output directory stayed empty. No Copy or Calendar action ran. [Signed result](egui/p306-date-egui-signed-time.jpg) · [Invalid time](egui/p306-date-egui-invalid-time.jpg)
