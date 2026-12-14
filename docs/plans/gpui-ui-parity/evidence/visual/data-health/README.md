# Storage Health Windows reference

The stock frontend ran stable launcher `EF9F3196EA58B71FCA7107BA6630EB2E089608EA9388DDB987250942E2433B5D` in a disposable Data-only profile with both Paste Sequences shortcuts unset. `data health` returned `data health : Inspect persistent data health` and opened the attached Data & Recovery dialog on Storage Health. The report showed the fixture Bookmarks store as Healthy and Actions as Missing (valid until created). Refresh repeated the status and the title X closed the dialog. The fixture Bookmarks bytes stayed unchanged and no pending recovery descriptor appeared.

The [stock capture](stock-disposable.jpg) shows the 760 × 560 attached window at the default launcher size. The Path column is beyond the first horizontal viewport. The replay exercised Health and did not select Backups, Recovery, Diagnostics, or any folder action.

## Paired Windows read-only Health

Both frontends ran stable build `556F4CBA5EF3A4659E6A00E65F742B2EBECA1C0BB7E4E5CE7BC6DF75621689C0`. Bookmarks was Healthy and Actions was Missing in both disposable profiles. Creating the synthetic empty Actions store and choosing Refresh changed its row to Healthy. Both frontends closed and reopened with bare `data`. GPUI Escape closed the reopened pane and restored Search focus. Both fixture stores kept SHA-256 `A5338D955B09046EC0B16F3A9625B7955C763AAE07DC722E474E6078745F932F`, and no pending recovery file appeared.

Final production build `C5DE026FB18BE898D5A27E2B95C6450DD1D47EB7D42B6A79797FB1BC7AC63AD6` paired the stable healthy report and title Close. GPUI rows now match the stock 32-pixel rhythm for ordinary statuses, with the full Path text beyond the horizontal viewport. The default workspace placement, tabs outside Health, and folder action remain open.

- [egui compact report](health-final-paired-egui.jpg)
- [GPUI compact report](health-final-paired-gpui.jpg)

## Paired Windows read-only Diagnostics

Both frontends ran stable build `27FEE3C46C297DDAB58B79EDF4545FF80F0B855DB51189FA26F497F2CC28DA14`. Both disposable profiles contained a synthetic malformed Actions store and healthy Bookmarks. In each frontend, `data health` opened Storage Health. Selecting Diagnostics showed the active data root, Actions startup, and the safe JSON failure location at line 1, column 34. The raw synthetic value that was visible in the prior stock build was absent from both Diagnostics reports. Selecting Storage Health returned to the same report, and title Close dismissed it.

The fixture Actions and Bookmarks bytes stayed unchanged, neither profile staged recovery, and both owned launchers exited. Clipboard and folder actions were outside this replay. Diagnostic tab styling, full keyboard and scroll interaction, and remaining Data & Recovery sections are open.

- [egui Diagnostics](diagnostics-paired-egui.jpg)
- [GPUI Diagnostics](diagnostics-paired-gpui.jpg)
