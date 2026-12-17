# Convert Panel evidence

## Stock conversion and retained draft

December 13, 2026, explicit egui on stable launcher SHA-256 `049DBD29C4450F7CB393F7AF640C8D87C2FEC670BA29488158D1263226BE9BAE`. Computer Use targeted `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. The 1516 × 937 dark launcher used a disposable profile with only the Convert Panel provider enabled and both Paste Sequence shortcuts unset.

`conv` published **conv: open convert panel**. Down and Return opened the attached Convert window with focus in Value. Typing `10` showed `10 m` without an explicit submit. Source Search `kilometer` exposed `km`. The independent target Search `mile` exposed `mi`. The result was `6.21371 mi`. Add target kept the first result and added a second target defaulting to `m`. Swap on Target 1 kept the amount and second target, exchanged source `km` and first destination `mi`, and produced `16.0934 km` and `16093.4 m`. [Initial window](egui/p305-convert-egui-empty.jpg) · [Distance with two targets](egui/p305-convert-egui-distance.jpg)

The scrollable Category menu exposed Base below the physical categories. Changing category kept Value and both filter strings, reset units to decimal, and reduced the target count to one. Changing the retained target filter to `hex` exposed the hexadecimal choice. Decimal `-42` converted to `ffffffffffffffd6 hex`. Title Close and reopening through `convert` preserved the category, value, target and result. [Signed Base result](egui/p305-convert-egui-base.jpg)

This run left Copy and Save Preferences untouched. No conversion preference file appeared in the disposable profile. Compact geometry and GPUI comparison remain open.

## Paired Windows Convert Panel

December 13, 2026, stable SHA-256 `1F4C87324EB3D94B4F3B00319E8CF0434B147CDFE83727E812CA9AD9D9DCF700`, targeted via the same process-backed Computer Use identity as the stock reference. Both modes used matched 1516 × 937 dark disposable profiles with only Convert Panel enabled and both Paste Sequence shortcuts unset.

In both frontends, `conv` opened the panel and Value took input immediately. With Value `10`, the independent filters `kilometer` and `mile` exposed the `km` and `mi` choices. The first result was `6.21371 mi`. Add target kept the first result and added `10000 m`. Swap on Target 1 gave `16.0934 km` and `16093.4 m`. GPUI exercised both accessible and pointer menu selection. Switching to Base preserved Value and filter strings. Target Search `hex` exposed the hexadecimal destination. Both showed `ffffffffffffffd6 hex` for `-42`. Input `oops` replaced the prior output with `Enter a valid base-10 integer`. Restoring `-42` recovered the prior result. Close and `convert` reopened the same draft. GPUI returned focus to Search and accepted direct typing after Close.

Both output directories remained empty and neither profile created a converter preference file. GPUI resized to a roughly 507 × 410 panel while the result remained visible. Matched compact stock geometry remains open. Stock uses tighter title/control placement, dropdowns for display preferences, Favorites stars, result Copy and Save Preferences. GPUI reads the saved display policy and leaves editing, Copy and Save open. Exact keyboard/menu replay and remaining visual criteria are pending.

- empty · [egui](egui/p305-convert-egui-paired-empty.jpg) · [GPUI](gpui/p305-convert-gpui-paired-empty.jpg)
- distance · [egui](egui/p305-convert-egui-paired-distance.jpg) · [GPUI](gpui/p305-convert-gpui-paired-distance.jpg)
- swapped · [egui](egui/p305-convert-egui-paired-swapped.jpg) · [GPUI](gpui/p305-convert-gpui-paired-swapped.jpg)
- base · [egui](egui/p305-convert-egui-paired-base.jpg) · [GPUI](gpui/p305-convert-gpui-paired-base.jpg)
- [Compact GPUI](gpui/p305-convert-gpui-compact.jpg)
