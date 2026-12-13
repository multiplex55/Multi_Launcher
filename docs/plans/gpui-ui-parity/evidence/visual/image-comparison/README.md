# Image Comparison evidence

## Stock exact PNG pair and chooser cancellation

December 13, 2026, explicit egui on stable launcher SHA-256 `8900FCF1697F84A5AF766651EA57703274CDB118649C2DD75BBA9E64D2ABC542`. Computer Use targeted `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. The disposable 1516 × 937 dark launcher enabled only Image Comparison and had both Paste Sequence shortcuts unset.

`imgdiff` opened Image Comparison. Native Open A and Open B displayed parented file dialogs. Keyboard entry through each already-focused filename field loaded the exact synthetic PNG. A was 32 × 24 with SHA-256 `461C62DB593861E000FE6C8D32089D5D21950107CB6182179250495C12D5AB26`. B was 36 × 26 with SHA-256 `022BE7AD176CDA6E7843CFA60ABDBA610503B19476BA8670213EF8747CB4B957`. The images shared a flat opaque fill except for one changed pixel at (4, 5).

Both source modes rendered. Difference reported `1 changed · 0 A-only · 168 B-only · 0 neither` on the 36 × 26 top-left-aligned canvas. Canceling a second Open A retained the exact current pair. Both input hashes were unchanged after shutdown and the owned output directory remained empty. No clipboard action ran. [Empty](egui/p309-image-compare-egui-empty.jpg) · [A](egui/p309-image-compare-egui-a.jpg) · [B](egui/p309-image-compare-egui-b.jpg) · [Difference](egui/p309-image-compare-egui-difference.jpg)

## Paired Windows file comparison

Both frontends ran on December 13, 2026 from corrected stable SHA-256 `689F56F2A8552A8864EDB01438B135980BD7F0F78C9AFBE94CDB83326ABB2D88` with the same disposable provider, theme, geometry and shortcuts as the stock reference. Native keyboard entry into each owned chooser loaded the exact A and B PNGs. Both showed the corresponding source and Difference views, the top-left-aligned shared canvas and `1 changed · 0 A-only · 168 B-only · 0 neither`. Accessibility remained active through the GPUI pair and legend.

Canceling a replacement kept both images and the comparison. Selecting the separate five-byte invalid PNG produced a format error and retained the last accepted pair in both frontends. GPUI displayed the previous-comparison status. Closing and reopening cleared prior inputs, and GPUI returned typing focus to Search. All three fixture hashes stayed unchanged and both owned output directories stayed empty.

The GPUI presenter uses Difference as its initial available paired view. Stock also supports Wipe, Zoom and Pop Out. Canvas sizing, title position and density differ. Keep clipboard, Wipe, advanced camera, native hosting, compact and broader input replay open.

- empty · [egui](egui/p309-image-compare-egui-paired-empty.jpg) · [GPUI](gpui/p309-image-compare-gpui-paired-empty.jpg)
- a · [egui](egui/p309-image-compare-egui-paired-a.jpg) · [GPUI](gpui/p309-image-compare-gpui-paired-a.jpg)
- b · [egui](egui/p309-image-compare-egui-paired-b.jpg) · [GPUI](gpui/p309-image-compare-gpui-paired-b.jpg)
- difference · [egui](egui/p309-image-compare-egui-paired-difference.jpg) · [GPUI](gpui/p309-image-compare-gpui-paired-difference.jpg)
- failed · [egui](egui/p309-image-compare-egui-paired-failed.jpg) · [GPUI](gpui/p309-image-compare-gpui-paired-failed.jpg)
