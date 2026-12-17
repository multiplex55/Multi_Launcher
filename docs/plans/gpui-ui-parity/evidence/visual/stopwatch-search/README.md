# Stopwatch Search visual evidence

## Paired Windows Start, Pause, Resume and Stop

Explicit egui and GPUI ran the stable launcher `043A0B78243E4704768A570D53CF2125CFBB2EFCDFA8094DEA08B0493EB94C8F` against matched disposable Stopwatch profiles. Both Paste Sequence shortcuts were unset. Both modes started `Parity stopwatch`, displayed its elapsed time in `sw list`, paused it, resumed it and removed that exact watch with `sw stop`. Both recorded one History entry for each of the four mutations using Enter and the corresponding `stopwatch:*` action. Settings remained semantically equal after normal exit. [Stock Start](egui/p217-stopwatch-egui-start.jpg) · [GPUI Start](gpui/p217-stopwatch-gpui-start.jpg) · [Stock list](egui/p217-stopwatch-egui-list.jpg) · [GPUI list](gpui/p217-stopwatch-gpui-list.jpg)

The displayed GPUI time advanced from 4.59 to 9.64 seconds across observations. A selected row survived a clock-label change and Enter recorded one read-only `stopwatch:show:1` action. The paused value stayed at 28.86 seconds across two observations. The frontend switch shortcut displayed the instruction to stop active Stopwatches before restarting and left the same process and watch running in its paused state. Resume raised its elapsed value to 34.36 before Stop. [Stock paused](egui/p217-stopwatch-egui-paused.jpg) · [GPUI paused](gpui/p217-stopwatch-gpui-paused.jpg) · [GPUI switch refusal](gpui/p217-stopwatch-gpui-restart-refusal.jpg)

Stopwatch plugin settings, Dashboard widget actions and other original G23 behavior remain open.
