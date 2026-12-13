# Password Generator evidence

## Stock concealed generation and retirement

December 13, 2026, explicit egui on stable launcher SHA-256 `4717C21679D663405CF0949E153F48CCAC891369CA65F0585016BB877EDC52AE`. Computer Use targeted `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. Both 1516 × 937 dark launcher runs used disposable profiles with only Random enabled and both Paste Sequence shortcuts unset. Separate profiles preseeded the stock 20-character password policy and the stock six-word passphrase policy.

Bare `password` published Open Password Generator. Down and Return opened the attached utility. Generate switched to Regenerate and exposed only the constant twelve-bullet mask and entropy to the captured UI. The password policy showed 128 bits. The passphrase policy showed 77 bits and stated that fixed capitalization and separators contribute zero bits. Regenerate returned to the same concealed state in both runs. Close and warm reopen showed Generate and disabled Reveal with no prior result or entropy. Both owned output directories stayed empty. The persisted generator preferences matched the untouched sibling profiles after shutdown. [Password](egui/p307-password-egui-concealed.jpg) · [Passphrase](egui/p307-passphrase-egui-concealed.jpg) · [Reopen](egui/p307-password-egui-reopen.jpg)

Reveal and Copy were untouched. The body of each generated result remained concealed throughout the runs.

## Paired Windows concealed generation

Stable SHA-256 `DF5E61E36D96A2DB503193439ECCE4095831AC350DBE08DCA476E14F9B85FCAF` ran in both frontends on December 13, 2026. Four disposable runs matched geometry, theme, provider, shortcut configuration and preseeded policy. Bare `password` opened the utility. An unrelated Search exclusion retained the opener, and the exclusion targeting `password:generator` hid it in both modes.

Generate and Regenerate displayed the same fixed twelve-bullet mask and entropy in both frontends. The 20-character profile displayed 128 bits. The six-word passphrase displayed 77 bits and the fixed-capitalization and separator message. Close restored a fresh Generate state with no result or entropy after reopening. GPUI returned typing focus to Search after title Close and dismissed the reopened utility on Escape. Every owned output folder stayed empty and each persisted generator policy matched its starting values.

The paired captures show only concealed output. GPUI policy widgets are read-only and Reveal and Copy are disabled. Editing and saving policy, protected publication, native hosting and remaining presentation criteria stay open.

- Password · [egui](egui/p307-password-egui-paired-concealed.jpg) · [GPUI](gpui/p307-password-gpui-paired-concealed.jpg)
- Passphrase · [egui](egui/p307-passphrase-egui-paired-concealed.jpg) · [GPUI](gpui/p307-passphrase-gpui-paired-concealed.jpg)
- Reopen · [egui](egui/p307-password-egui-paired-reopen.jpg) · [GPUI](gpui/p307-password-gpui-paired-reopen.jpg)
