# Recycle Bin Search and confirmation

## Stock Windows reference

December 13, 2026, explicit egui on stable launcher SHA-256 `D11B593F0DDD36ECDFBBAB3F1820AFCA3FD463C0FDFD304BB845BD9130954BED`. The Computer Use application was `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. The disposable profile enabled the Recycle Bin plugin and destructive confirmation, with both Paste Sequence shortcuts unset. The dark launcher measured 1516 × 937 physical pixels.

Bare `rec` yielded a single Clean Recycle Bin row. Moving to that row and pressing Return opened the 340-pixel-wide centered Confirm destructive action prompt, with Empty recycle bin, Triggered by enter, This action cannot be undone, and Confirm followed by Cancel. Cancel dismissed the prompt and kept the result. The Confirm control remained untouched. The shared Windows Recycle Bin was left alone. [Search](egui/p221-recycle-egui-search.jpg) · [Confirmation](egui/p221-recycle-egui-confirm.jpg)
