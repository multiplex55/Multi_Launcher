# Image Comparison evidence

## Stock exact PNG pair and chooser cancellation

December 13, 2026, explicit egui on stable launcher SHA-256 `8900FCF1697F84A5AF766651EA57703274CDB118649C2DD75BBA9E64D2ABC542`. Computer Use targeted `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. The disposable 1516 × 937 dark launcher enabled only Image Comparison and had both Paste Sequence shortcuts unset.

`imgdiff` opened Image Comparison. Native Open A and Open B displayed parented file dialogs. Keyboard entry through each already-focused filename field loaded the exact synthetic PNG. A was 32 × 24 with SHA-256 `461C62DB593861E000FE6C8D32089D5D21950107CB6182179250495C12D5AB26`. B was 36 × 26 with SHA-256 `022BE7AD176CDA6E7843CFA60ABDBA610503B19476BA8670213EF8747CB4B957`. The images shared a flat opaque fill except for one changed pixel at (4, 5).

Both source modes rendered. Difference reported `1 changed · 0 A-only · 168 B-only · 0 neither` on the 36 × 26 top-left-aligned canvas. Canceling a second Open A retained the exact current pair. Both input hashes were unchanged after shutdown and the owned output directory remained empty. No clipboard action ran. [Empty](egui/p309-image-compare-egui-empty.jpg) · [A](egui/p309-image-compare-egui-a.jpg) · [B](egui/p309-image-compare-egui-b.jpg) · [Difference](egui/p309-image-compare-egui-difference.jpg)
