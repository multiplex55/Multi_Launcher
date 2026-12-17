# Folder Size matched Windows replay

Both frontends scanned the same generated tree, with a 3-byte top-level file, a 5-byte file under Nested, and an empty directory. Folder selection stayed idle until Scan. Recursive scan reported 8 bytes and zero issues. The report exposed Nested, top.bin, and Empty. Both showed the table and treemap. Opening Nested and navigating Up retained the original report, and the next explicit nonrecursive scan returned 3 bytes. Pop Out and Dock preserved that result. Both owned processes exited 0.

| View | Stock egui | GPUI |
| --- | --- | --- |
| Recursive table | [Table](egui/recursive-table.jpg) | [Table](gpui/recursive-table.jpg) |
| Recursive combined view | [Both](egui/recursive-both.jpg) | [Both](gpui/recursive-both.jpg) |
| Native nonrecursive window | [Native](egui/native-nonrecursive.jpg) | [Native](gpui/native-nonrecursive.jpg) |

The stock attached tool uses its own internal floating frame and places the table and treemap side by side. GPUI displays an inline attached pane and stacks the combined views. The replay covered scan and read-only navigation without exercising clipboard, Explorer, or File Search prefill. [Validation](../../../VALIDATION_LOG.md#g10-p201-folder-size-matched-windows-replay)

## File Search prefill baseline

In both frontends, right-clicking the exact Nested directory result and choosing Analyze folder size staged the same path with Scan still idle. Stock brought Folder Size forward and the explicit scan returned 5 bytes. In the inline GPUI presentation, File Search covered the Scan button. Closing the source window exposed Scan and the same explicit 5-byte result. [Stock prefill](egui/file-search-prefill.jpg) · [GPUI inline overlap](gpui/inline-prefill-occlusion.jpg)

## Floating report comparison

GUI ID Folder Size (P2.01), Windows, December 3, 2026, owned disposable profile, inherited theme and scale from the matched launcher fixture. The launcher capture baseline is 1516 × 937 physical pixels. Entry route was File Search on the generated fixture, right-click Nested, then Analyze folder size. The 5-byte `detail.bin` was scanned explicitly and selected in Both.

[Attached prefill](gpui/floating-prefill.jpg) · [Both](gpui/floating-both.jpg) · [After move and resize](gpui/floating-both-resized.jpg) use the intermediate `F2A5DBB3AB2879B9633FBF2EF97D94017341AE64F1900DC6DAB9C28E4C4C6429` binary based on `1ec2f462b`. [After native Dock](gpui/floating-docked.jpg) uses the corrected checkpoint candidate `938513FA9102AE905D0777A776CE1DCEC9238DADFE678D9D6E03CDE1558057D9`. The corrected candidate displayed the retained report after Dock. The process later overflowed after the Alt+F4 step, so the native lifecycle remains open. [Validation](../../../VALIDATION_LOG.md#g10-p201-folder-size-floating-report)

## Pointer-anchored report menu

December 3, 2026, owned dark-theme Windows fixtures at the shared 1516 × 937 physical launcher baseline. Both captures show the synthetic 5-byte `Nested/detail.bin` row with Copy and Reveal actions. Stock entered through `foldersize` and its picker in Table mode, candidate `1E47EADD38474B6D5FDE557A31DCCFF9A815D72C7DBEEC2BA47BE06FF8E684CE` from `1738fc4e0`. GPUI entered through File Search prefill and shows Both after Dock, candidate `675A016304A309D0148A659B3E0FD427C8D37B7AD14D931BD6B31130F2C18E75`. The stock toolbar groups scan actions and the recursive toggle on one line. GPUI still spreads them across rows. [Stock](egui/row-menu.jpg) · [GPUI](gpui/row-menu.jpg) · [Validation](../../../VALIDATION_LOG.md#g10-p201-folder-size-pointer-anchored-actions)

## Compact toolbar and active cancellation

December 3, 2026, Windows GPUI attached after native Dock, dark disposable profile at the 1516 × 937 physical launcher baseline. Candidate `315A5EA015210DE2F8DD36E743B2E36E402245B653959718311FBB757D280535` was built atop `af143ce60`. The File Search prefill pointed to the synthetic `ActiveBatch` tree. The screenshot shows the compact wrapping toolbar and Cancelled status after the second scan was cancelled in its attached host. Stock grouped its ordinary controls on one row in the preceding comparison. [GPUI capture](gpui/compact-toolbar.jpg) · [Validation](../../../VALIDATION_LOG.md#g10-p201-folder-size-active-scan-rehosting)

## Paired Scan Refresh and Cancel

Both explicit frontends used artifact SHA-256 `EBC6B69B8C11FBDD5DE8B31C1C480A764EFED9BA003C04E677F15111B83C2FF5`. Staged idle controls matched, as did 8-byte Scan and 12-byte Refresh results. Both showed enabled active controls and the frozen subtotal after Cancel. GPUI also kept Scan and Refresh reachable at compact attached dimensions. Stock showed a separate cancellation banner and a smaller fresh native frame.

- Stock [Idle controls](egui/p201-scan-egui-idle.jpg) · [Scan](egui/p201-scan-egui-complete.jpg) · [Refresh](egui/p201-scan-egui-refresh.jpg) · [Native report](egui/p201-scan-egui-native.jpg) · [Active scan](egui/p201-scan-egui-active.jpg) · [Cancelled](egui/p201-scan-egui-cancel.jpg)
- GPUI [Idle controls](gpui/p201-scan-gpui-idle.jpg) · [Scan](gpui/p201-scan-gpui-complete.jpg) · [Refresh](gpui/p201-scan-gpui-refresh.jpg) · [Native report](gpui/p201-scan-gpui-native.jpg) · [Active scan](gpui/p201-scan-gpui-active.jpg) · [Cancelled](gpui/p201-scan-gpui-cancel.jpg) · [Compact attached controls](gpui/p201-scan-gpui-compact.jpg)

## Paired fresh Folder Size native geometry

December 13, 2026, stable launcher SHA-256 `49D09F267B1C63A29960C30C64C9D472D264DFDEC490495CF1F9F230EA51BF98`. Both frontends popped out a completed 12-byte report with the same four top-level rows. The [stock](egui/p201-geometry-egui-native.jpg) and [GPUI](gpui/p201-geometry-gpui-native.jpg) frames were both 902 × 652. The default origins differ. Dock preserved the report. A cold GPUI remembered Pop Out with empty geometry also used 902 × 652. The [saved bounds](gpui/p201-geometry-gpui-saved.jpg) case used the saved origin and dimensions after the measured DWM frame inset. [Validation](../../../VALIDATION_LOG.md#p201-folder-size-fresh-native-geometry)
