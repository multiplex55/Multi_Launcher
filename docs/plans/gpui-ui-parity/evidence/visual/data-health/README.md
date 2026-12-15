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

## Stock Windows Backups reference

The stock frontend on `27FEE3C46C297DDAB58B79EDF4545FF80F0B855DB51189FA26F497F2CC28DA14` listed two synthetic manifests in descending order. Both labels reported `Complete` and `1 stores`. Selecting `owned-backup-1` and clicking Refresh list retained that selection, visible in the [stock Backups capture](stock-backups-reference.jpg). The replay left Create backup and Recovery controls untouched and closed the owned launcher.

## Paired read-only Backups behavior

Stable build `6ED0DEFBAF2671A95BE7ED991F9C0E850EDA90391F31ABEFC50C4105D5074C74` showed both snapshot labels in the same newest-first order in both frontends. Both accepted selection of `owned-backup-1` and Refresh list. The [GPUI compact capture](backups-gpui-confirmed-compact.jpg) confirms the older snapshot stayed selected after Refresh, and Escape closed the pane. The same-artifact stock capture showed a white client area even as the accessibility tree reported the rows and controls. The earlier rendered stock reference confirms its selection behavior. Matched full-size appearance, keyboard navigation and title Close evidence remain open. Both profiles retained their two synthetic manifests and did not stage recovery. All owned launchers exited.

## Stock Windows Recovery review reference

The stock frontend on `6ED0DEFBAF2671A95BE7ED991F9C0E850EDA90391F31ABEFC50C4105D5074C74` showed Restore selected backup enabled for the owned Bookmarks snapshot and disabled for Actions, which the snapshot did not include. The two exact review prompts were `Restore Bookmarks from backup owned-backup-1?` and `Reset Bookmarks to its default state?`.

During an initial compact-window preflight, the attempted stock Cancel interaction instead staged Reset Bookmarks in the disposable profile. The launcher had exited, so the exact descriptor was quarantined before another launch. Live and backup fixture bytes remained unchanged. A clean follow-up dismissed both exact reviews with Escape and verified that no descriptor appeared. Use that dismissal route for the paired stock review while the stock visual surface is clipped. This reference does not establish a successful pointer Cancel on the clipped stock surface.

## Paired Windows Recovery review and cancellation

Stable build `20FBF84E8DEDBDA7CCB6896DFF2511EF08093D320416CEEFE584F1F4C3890255` exposed the exact Bookmarks Restore and Reset reviews on both frontends. Stock used verified keyboard focus on the exact row before opening each review and Escape to dismiss it. The stock capture still showed a white client area. GPUI left Confirm disabled, escaped Restore, and used the visible Cancel button for Reset. Physical Space after GPUI Escape reopened the exact issuing Restore review, although UI Automation's top-level focus field still identified Search.

Both live and backup fixture bytes remained unchanged, neither profile produced a pending descriptor in the paired runs, and all owned launchers exited. Matched stock appearance and exact UI Automation focus announcement remain open. The GPUI Confirm and next-launch effects have separate acceptance.

- [GPUI Restore review](recovery-restore-gpui.jpg)
- [GPUI Reset review](recovery-reset-gpui.jpg)

## Recovered Windows Bookmarks staging and startup evidence

The disposable-profile artifacts from December 13 show a staged Bookmarks Reset and a staged Restore from `owned-stage-restore` in GPUI. The egui profiles retained the two exact format-3 pending descriptors and unchanged live Bookmarks. The GPUI profiles had no pending descriptor after startup. Their adjacent pre-Reset and pre-Restore backups both match the original live Bookmarks bytes, with SHA-256 `EA99F10801B7F26BA0B070380575EEEA492C4489F73E63C5BBB40FDE645F237F`.

The post-Reset GPUI store contains `[]`. The post-Restore GPUI store matches the snapshot bytes, with SHA-256 `8A73F4D37412808CDD88963597EE147D70041F507EF684DDAD65DC4835E4D821`. The unrelated Clipboard Modifiers file is byte-identical across all four profiles. The stable executable found alongside this run has SHA-256 `193B0F30A3D0B2E775780C61AF318E9A70644946E84D1E3EF36592ECAC4098AA`. The original controller application ID and build transcript were unavailable in the recovered records. These compact captures document the staged results. Matched appearance and broader Recovery criteria remain open.

- [GPUI staged Reset](recovery-staged-reset-gpui.jpg)
- [GPUI staged Restore](recovery-staged-restore-gpui.jpg)

## GPUI Reset after publication ordering fix

Stable `target/fast-dev/multi_launcher.exe` built from `aa5c6814` had SHA-256 `BD8989D9C1F725705050C719E87B4387B855AC9188382919C7AFA52128E70CE6`. Windows Computer Use targeted `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. In an isolated profile with both Paste Sequence shortcuts unset, Search opened Data & Recovery. Recovery showed the exact Bookmarks Reset prompt and acknowledged the staged action after Confirm. The descriptor named Bookmarks and live Bookmarks bytes stayed unchanged until restart.

File → Close Application exited the staging process. On the next explicit GPUI launch, the pending descriptor was consumed, the store held `[]`, the pre-Reset backup matched the original Bookmarks SHA-256 `EA99F10801B7F26BA0B070380575EEEA492C4489F73E63C5BBB40FDE645F237F`, and Actions remained byte-identical. The [compact staged Reset capture](recovery-reset-gpui-aa5c6814.jpg) measured 992 × 707. It establishes the staged state for this run.

After the restart, Computer Use returned `foreground window did not report a process id` after window discovery and a refreshed handle. A separate disposable Restore launcher returned the same error after discovery and explicit activation. Both remaining owned processes were closed and the unused Restore profile had no pending descriptor. Current-artifact Restore, paired egui replay and matched 1516 × 937 visual comparison remain open.

## Paired Bookmarks Restore and stock Reset

On stable source `9da1f8fa` with SHA-256 `4A43C05B7A7CC0632B417B0C926C3B769E039293EAF6CA75191B3E36E61DED2B`, both native frontends selected `owned-stage-restore`, confirmed the exact Bookmarks Restore, and staged the pending descriptor with unchanged live bytes. Each profile used the same synthetic snapshot contents and both Paste Sequence shortcuts were unset. On the next explicit launch of each frontend, the descriptor was consumed, the store matched snapshot SHA-256 `8A73F4D37412808CDD88963597EE147D70041F507EF684DDAD65DC4835E4D821`, and the adjacent pre-Restore copy matched original SHA-256 `EA99F10801B7F26BA0B070380575EEEA492C4489F73E63C5BBB40FDE645F237F`. The unrelated Actions bytes stayed unchanged.

On the same binary, stock Reset staged exact Bookmarks against the identical original fixture. Its next egui launch installed `[]`, preserved the original bytes, consumed the pending descriptor and left Actions unchanged. Those outcomes match the earlier GPUI Reset on the same Recovery source. The compact 992 × 707 captures still show differences in workspace placement, density and staged status wording. All owned replay processes exited. Broader Data & Recovery controls and visual equivalence remain open.

- [GPUI staged Restore](g06-restore-staged-gpui-9da1f8fa.jpg)
- [egui staged Restore](g06-restore-staged-egui-9da1f8fa.jpg)
- [egui staged Reset](g06-reset-staged-egui-9da1f8fa.jpg)
