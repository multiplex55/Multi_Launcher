# CPU Usage List Windows evidence

The stock reference used the stable Windows launcher with SHA-256 `6B4CDC66D67A7146A4DB565D3CE2DA2941D0AF11B64B720043D29B02016D80C1` and a disposable SysInfo-only profile with both Paste Sequences shortcuts unset. Entering `info cpu list 0` exposed `Top 0 CPU processes : SysInfo`. Activating that row opened the attached CPU Usage window with the Processes heading, separator, title close and footer Close. Activating the footer dismissed the utility. The launcher was then closed.

The [stock empty capture](stock-empty-baseline.jpg) shows a roughly 340 × 127 physical-pixel utility at (17, 47) within the 1516 × 937 launcher. The zero-count fixture displays no process names. This capture establishes the stock reference for layout and dismissal. Positive native ranking remains open for an isolated Windows session with owned processes.

## Paired Windows zero-count replay

Both frontends ran the stable executable with SHA-256 `C2D689EAD8F2DDDE59EE37493D46A0B6E5D68605EF5A8C79CD9FA9E830802BCF` from separate disposable SysInfo-only profiles. Both omitted a result for `info cpu list bad`, opened CPU Usage from the exact zero-count result, and dismissed it with the footer Close. Search subsequently showed the exact passive one-count result in both frontends. Both owned launchers exited.

The empty utility measured about 340 × 127 physical pixels in both snapshots. GPUI used a lower workspace-relative position and differed in heading weight, collapse availability, and footer styling. Positive Windows ranking, collapse behavior, and saved geometry remain open.

- [egui empty CPU Usage](cpu-list-paired-egui-empty.jpg)
- [GPUI empty CPU Usage](cpu-list-paired-gpui-empty.jpg)
