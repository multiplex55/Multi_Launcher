# Aggregate System Information evidence

## Stock aggregate Search

December 13, 2026, explicit egui on stable SHA-256 `65F4382BFEC3D5BADD33649381BB66E4D46DB00AA01CCCE4A0EE1E3AC87048EC`. Computer Use targeted `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. The disposable 1516 × 937 dark launcher enabled only SysInfo and had both Paste Sequence shortcuts unset.

Bare `info` initially had no snapshot. When the worker published, Search showed CPU usage, Memory usage and Disk usage in that order, each with a rounded whole percentage. `info cpu`, `info mem` and `info disk` each showed only the corresponding row. Percentages are live and varied between runs. No result was activated and no process list, system action or clipboard effect ran. [Aggregate results](egui/p310-sysinfo-egui-aggregate.jpg)

## Paired Windows aggregate Search

Both frontends ran from stable SHA-256 `0F6120E283DE99EC34CD87F7CFAA7B441EDF9DA54B3E495390E19D4C46E49F42` with the same disposable geometry, only SysInfo, and both Paste Sequence shortcuts unset. Cold bare `info` published CPU usage, Memory usage and Disk usage in stock order after the sample. The three subqueries returned the single corresponding row. The observed CPU value varied between the sequential runs. Memory and disk were 26% and 59% in both paired samples. Switching to an unrelated query displayed no retained aggregate rows. GPUI omitted the deferred CPU List route. Both app processes exited and no output was produced.

The shared GPUI sampler acquires aggregate counters without process names or PIDs. No row activation, process view, or platform effect was part of the native replay. [egui](egui/p310-sysinfo-egui-paired-aggregate.jpg) · [GPUI](gpui/p310-sysinfo-gpui-paired-aggregate.jpg)
