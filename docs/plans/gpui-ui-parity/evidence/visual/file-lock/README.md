
# File Lock Inspector visual baseline

GUI ID File Lock Inspector, P2.02. December 3, 2026, Windows dark disposable profiles, matched 1516 × 937 physical launcher captures at the same display scaling. Candidate `315A5EA015210DE2F8DD36E743B2E36E402245B653959718311FBB757D280535` built from the source committed in `1e025c9e9`. All screenshots show the attached presentation. The fixture was `target/file-lock-parity-fixture/locked-parity.bin`, held by one owned PowerShell process.

- [Stock holder](egui/owned-holder.jpg) used `filelock`, native file picker, then explicit Inspect. A compact floating window contains the command row, selected file, inspection status and separately labeled process details.
- [GPUI File Search prefill](gpui/file-search-prefill.jpg) used the exact synthetic file result and Inspect file users. File Search covered the inline Inspector. [GPUI holder](gpui/owned-holder.jpg) shows the report after closing File Search and explicitly inspecting. The flat process button and full-width presentation switch differ from stock.

Both frontends reported the same PID and creation FILETIME. Stock refresh after release cleared the process. GPUI preserved selection in the completed report through Pop Out and Dock. [Validation](../../../VALIDATION_LOG.md#g10-p202-file-lock-baseline-and-prefill-obstruction)

## Floating Inspector candidate

December 3, 2026, paired GPUI screenshots at 1516 × 937 physical pixels on the same dark disposable profile. Candidate `4B06F666B47E75A6D24CF6E13672D45DF7A1C65FC10CF364FA4B82F3786568F3` was built atop `7c0a384c4`. The disposable file and System32 PowerShell holder were used for the exact File Search entry route. [Idle prefill](gpui/floating-prefill.jpg) shows the Inspector in front of the still-open source. [Selected holder after Dock](gpui/floating-holder.jpg) shows the preserved selection and enabled Reveal. Default-size GPUI still truncates the flat process row and should adopt the stock split details on the next pass. [Validation](../../../VALIDATION_LOG.md#g10-p202-file-lock-floating-workspace)

## Structured report at narrower width

December 3, 2026, same dark 1516 × 937 physical Windows launcher baseline. Candidate `4895A5478D45588741CEBE5604BC22BB5BA7B22B733832CD7148D33307EBC55C` built atop `255c5e87f`. The attached Inspector was moved and narrowed with File Search still open. The owned PowerShell process was selected with Shift+Tab and Enter. PID, start and raw FILETIME, and the complete executable path remain separately readable. [Structured report](gpui/structured-report.jpg) · [Validation](../../../VALIDATION_LOG.md#g10-p202-file-lock-structured-report-and-keyboard)

## Paired Inspect, Refresh and snapshot readiness

December 13, 2026, candidate `49D09F267B1C63A29960C30C64C9D472D264DFDEC490495CF1F9F230EA51BF98`. [Stock holder](egui/p202-controls-egui-holder.jpg) and [GPUI holder](gpui/p202-controls-gpui-holder.jpg) both show separate Inspect and Refresh, enabled Copy snapshot and the same PID and FILETIME. [Stock released](egui/p202-controls-egui-released.jpg) and [GPUI released](gpui/p202-controls-gpui-released.jpg) show the empty current report after Refresh. Clipboard access was not invoked. [Validation](../../../VALIDATION_LOG.md#p202-file-lock-inspect-refresh-and-snapshot-readiness)

## Paired fresh native geometry

December 13, 2026. [Stock](egui/p202-geometry-egui-native.jpg) and [GPUI](gpui/p202-geometry-gpui-native.jpg) both opened at 762 × 552. The [saved-bounds case](gpui/p202-geometry-gpui-saved.jpg) retained its different frame. [Validation](../../../VALIDATION_LOG.md#p202-file-lock-fresh-native-geometry)
