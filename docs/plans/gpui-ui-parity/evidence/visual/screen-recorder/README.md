# Screen Recorder evidence

## Stock setup and duration validation

December 13, 2026, explicit egui on stable SHA-256 `901C8AB39B8F5DD34E5A64CB0C4E7AE37FE1CE43A6F957F1CC92DD0C89DCAE12`. Computer Use targeted `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe` with a disposable profile, only Recording enabled, both Paste Sequence shortcuts unset and the 1516 × 937 dark launcher.

Bare `record` published separate Open Screen Recorder and Stop Screen Recording rows. Opening setup showed stock Display / region and GIF defaults, FPS 10, Fit scale, duration 30, unchecked Include cursor and the explicit output action. Duration `1001` disabled Choose output and record. Duration `0` restored it as Unlimited. The run ended with the output action untouched, no Recording controller, and an empty owned output folder. No display or window capture ran. The earlier [stock chooser cancellation receipt](../../../VALIDATION_LOG.md) remains applicable. [Setup](egui/p308-recorder-egui-setup.jpg) · [Invalid duration](egui/p308-recorder-egui-invalid-duration.jpg) · [Unlimited](egui/p308-recorder-egui-unlimited.jpg)
