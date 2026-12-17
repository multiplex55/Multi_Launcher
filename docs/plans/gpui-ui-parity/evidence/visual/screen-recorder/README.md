# Screen Recorder evidence

## Stock setup and duration validation

December 13, 2026, explicit egui on stable SHA-256 `901C8AB39B8F5DD34E5A64CB0C4E7AE37FE1CE43A6F957F1CC92DD0C89DCAE12`. Computer Use targeted `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe` with a disposable profile, only Recording enabled, both Paste Sequence shortcuts unset and the 1516 × 937 dark launcher.

Bare `record` published separate Open Screen Recorder and Stop Screen Recording rows. Opening setup showed stock Display / region and GIF defaults, FPS 10, Fit scale, duration 30, unchecked Include cursor and the explicit output action. Duration `1001` disabled Choose output and record. Duration `0` restored it as Unlimited. The run ended with the output action untouched, no Recording controller, and an empty owned output folder. No display or window capture ran. The earlier [stock chooser cancellation receipt](../../../VALIDATION_LOG.md) remains applicable. [Setup](egui/p308-recorder-egui-setup.jpg) · [Invalid duration](egui/p308-recorder-egui-invalid-duration.jpg) · [Unlimited](egui/p308-recorder-egui-unlimited.jpg)

## Stock owned Window GIF chooser cancellation

The stock launch on SHA-256 `DF5E61E36D96A2DB503193439ECCE4095831AC350DBE08DCA476E14F9B85FCAF` selected the exact synthetic `RecorderOwned-C1-17ea` target from the Window source. The stable fixture SHA-256 was `1431166AE119A1B2B9161286B73D52EB736662855CBE6E0B44567886ABD3A003`, launched with `--window RecorderOwned-C1-17ea 120 120 480 320`. Stock reported a frozen 466 × 313 physical-pixel canvas in GIF mode. The parented Save As offered `Recording.gif`. Escape canceled it and retained the exact selected target. The fixture and launcher closed, the owned output folder stayed empty and no controller or capture started. [Owned setup](egui/p308-recorder-egui-window-gif.jpg) · [After Cancel](egui/p308-recorder-egui-window-gif-cancel.jpg)

## Paired Windows Window GIF setup

Both frontends ran on stable SHA-256 `8900FCF1697F84A5AF766651EA57703274CDB118649C2DD75BBA9E64D2ABC542` with the same disposable setup and 1516 × 937 dark launcher. The stable owned fixture remained `1431166AE119A1B2B9161286B73D52EB736662855CBE6E0B44567886ABD3A003` with exact title `RecorderOwned-C1-17ea` and 480 × 320 outer bounds.

Bare `record` showed separate Open and Stop rows. Open presented setup. Both presenters selected the exact synthetic Window target in GIF mode. Duration `1001` disabled the output action. Duration `0` restored it. Both frontends opened the parented Save As offering `Recording.gif`, and Escape canceled it. The exact Window and Unlimited remained with the chooser enabled again. GPUI closed setup and returned typing to Search. All four owned processes exited and both output folders were empty. No controller or capture started.

Stock displayed the 466 × 313 frozen canvas in setup. GPUI freezes physical bounds on explicit chooser admission, with passive canvas/status and remaining source controls open. GPUI uses keyboard navigation to select from UIA list items whose option names were unavailable in the native accessibility tree. The active positive path and controller remain a separate G19-C2 checkpoint.

- Owned Window setup · [egui](egui/p308-recorder-egui-paired-window-gif.jpg) · [GPUI](gpui/p308-recorder-gpui-window-gif.jpg)
- Invalid duration · [egui](egui/p308-recorder-egui-paired-window-invalid.jpg) · [GPUI](gpui/p308-recorder-gpui-window-invalid.jpg)
- Cancel preserves Unlimited · [egui](egui/p308-recorder-egui-paired-window-gif-cancel.jpg) · [GPUI](gpui/p308-recorder-gpui-window-gif-cancel.jpg)

## Paired Windows Window GIF Stop and Discard

Both frontends ran on December 13, 2026 from stable SHA-256 `65F4382BFEC3D5BADD33649381BB66E4D46DB00AA01CCCE4A0EE1E3AC87048EC`. The same fixture binary and `RecorderOwned-C1-17ea` title and bounds from the setup replay were used. Only the owned synthetic window was selected. GPUI confirmed the exact fixture PID and HWND before choosing the output path. The Window route used the canonical Windows Graphics Capture item for that HWND. No display or region capture was used.

Both modes opened their independent native Recording window and used its Stop button. Both produced 466 × 313 GIF files. The egui file had 98 frames and SHA-256 `C8005E17D517AEEF7AEE7F47F108298CEE018A199F3DFBDC0AA19D310959137A`. GPUI had 52 frames and SHA-256 `69ABC4DC9BD34BD825F71E23CE2E638944BBCB18BCE57C423A6FD8CAE8342385`. Different human stopping times account for the recorded run lengths. The first decoded frames had zero differing pixels. A separate active Discard in each frontend closed its controller, produced no destination or residual staging, and preserved the prior stopped output. GPUI also closed the attached setup during a third capture and saved a 466 × 313 GIF from the independent controller. The launcher remained listed during the attempted native hide, so the fake hidden-owner coverage is the current evidence for that boundary. All owned processes exited.

GPUI capture retains the stock Window GIF scope and exact selected request. Native hidden launcher, timed expiry, Search Stop, compact geometry, countdown keyboard, restart/quit replay, additional targets, formats, and complete visual criteria remain open.

- Active controller · [egui](egui/p308-recorder-egui-c2-active.jpg) · [GPUI](gpui/p308-recorder-gpui-c2-active.jpg)
- Saved · [egui](egui/p308-recorder-egui-c2-saved.jpg) · [GPUI](gpui/p308-recorder-gpui-c2-saved.jpg)
- Returned after Discard · [egui](egui/p308-recorder-egui-c2-discarded.jpg) · [GPUI](gpui/p308-recorder-gpui-c2-discarded.jpg)
