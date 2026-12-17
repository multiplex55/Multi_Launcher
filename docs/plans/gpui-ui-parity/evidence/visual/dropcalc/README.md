# DropCalc evidence

## Stock probability Search

December 13, 2026, explicit egui on stable launcher SHA-256 `1F4C87324EB3D94B4F3B00319E8CF0434B147CDFE83727E812CA9AD9D9DCF700`. Computer Use targeted `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. The 1516 × 937 dark launcher used an isolated disposable profile with only DropCalc enabled and both Paste Sequence shortcuts unset.

Bare `drop` exposed `drop <p> <n>`. `drop 1/128 100` displayed `54.36% chance after 100 tries`. `drop 0.5 3` displayed `87.50% chance after 3 tries`. `drop 1/0 3` displayed no DropCalc result. Result rows were left unactivated and the system clipboard was untouched. [Fraction](egui/p305-dropcalc-stock-fraction.jpg) · [Decimal](egui/p305-dropcalc-stock-decimal.jpg)

## Paired Windows probability Search

The paired stable artifact SHA-256 was `6E0668DC36654ED4C994219B063C401AE63E77078E2CF9C971D0E2372EAC94A5`. Both disposable profiles matched the baseline provider, launcher geometry, theme and shortcut configuration. Both modes published the bare completion, exact fraction and decimal results, and no result for the malformed zero denominator. Both owned output folders remained empty. The passive replay made no clipboard call.

- Fraction · [egui](egui/p305-dropcalc-egui-paired-fraction.jpg) · [GPUI](gpui/p305-dropcalc-gpui-paired-fraction.jpg)
- Decimal · [egui](egui/p305-dropcalc-egui-paired-decimal.jpg) · [GPUI](gpui/p305-dropcalc-gpui-paired-decimal.jpg)

The existing checked scalar effect received the exact `54.36` value without an expression in the fake clipboard test. Native clipboard publication remains open. Non-finite result strings are excluded from GPUI checked Copy admission. Result-row typography and alignment differ.
