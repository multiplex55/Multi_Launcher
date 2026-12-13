# Convert Panel evidence

## Stock conversion and retained draft

December 13, 2026, explicit egui on stable launcher SHA-256 `049DBD29C4450F7CB393F7AF640C8D87C2FEC670BA29488158D1263226BE9BAE`. Computer Use targeted `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. The 1516 × 937 dark launcher used a disposable profile with only the Convert Panel provider enabled and both Paste Sequence shortcuts unset.

`conv` published **conv: open convert panel**. Down and Return opened the attached Convert window with focus in Value. Typing `10` showed `10 m` without an explicit submit. Source Search `kilometer` exposed `km`. The independent target Search `mile` exposed `mi`. The result was `6.21371 mi`. Add target kept the first result and added a second target defaulting to `m`. Swap on Target 1 kept the amount and second target, exchanged source `km` and first destination `mi`, and produced `16.0934 km` and `16093.4 m`. [Initial window](egui/p305-convert-egui-empty.jpg) · [Distance with two targets](egui/p305-convert-egui-distance.jpg)

The scrollable Category menu exposed Base below the physical categories. Changing category kept Value and both filter strings, reset units to decimal, and reduced the target count to one. Changing the retained target filter to `hex` exposed the hexadecimal choice. Decimal `-42` converted to `ffffffffffffffd6 hex`. Title Close and reopening through `convert` preserved the category, value, target and result. [Signed Base result](egui/p305-convert-egui-base.jpg)

This run left Copy and Save Preferences untouched. No conversion preference file appeared in the disposable profile. Compact geometry and GPUI comparison remain open.
