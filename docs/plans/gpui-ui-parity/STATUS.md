# GPUI parity status

## Current checkpoint

- Branch: `feat/gpui-ui-parity`
- Launcher key ownership `75514d761ecd3fce40cde2fb392e8b436965c0a4` and Notes Settings `b8a269b7a3e16b2aba965c656f36201154e9801f` were pushed and verified on GitLab. They follow Note Save Conflict `f670b109` and the Note Editor shortcut `fc1512de`.
- Latest committed HEAD `eff2671e570b689fa9e859a8d84bd8e29833d576` repairs and verifies archived evidence links. GitLab returned the exact SHA.
- At the latest evidence and Notes checkpoints, `origin` reported only its GitLab push URL. A separate read-only check of the GitHub alias required credentials. GitHub last confirmed `71a088b657b0ae7df821f1d94a3f688221bd9992`. Preserve the current remote configuration.
- The stable native artifact built from Recovery source `aa5c681432a8cf8cacfcd7774ac6285cf1819eeb`. The native Reset receipt is committed at `36d9700e31e483b9bf5baefaa090b64da15bb928`.

## Active work

G15/P0.11 [Calculation Pad Examples & Reference](gui/calculation-pad-reference.md) is under implementation. Stock opens an independently hosted reference browser from Config Menu → Tools. The shared catalog and insertion API exports passed eight stock and domain tests. The GPUI child is under source review before launcher checks.

G13/P0.07 Clipboard Modify Settings has a separate source package for the missing factory reset confirmation and exact timestamped backup. Its source ownership covers the Settings action module, canonical Clipboard Modify store, and the shared backup-name helper. It stays disjoint from Calculation Pad host integration.

G12/P0.09 Notes Settings and G05/P0.12 Search key ownership passed grouped focused checks. Ordinary Left and Right in an empty Grid reach the input caret, while populated Grid boundaries and physical keypad navigation remain owned by Search.

G06/P0.14 Recovery passed [80 focused Windows tests and current-artifact GPUI Bookmarks Reset](VALIDATION_LOG.md#p014-recovery-publication-after-authorization). The disposable next launch consumed the exact descriptor, preserved the original bytes and left Actions byte-identical.

## Immediate next actions

1. Implement the Calculation Pad Examples & Reference companion with the canonical catalog and insertion planner. Reuse retained child hosting patterns and keep the Pad as the sole editor and session owner.
2. Batch paired verification for the conflict form, source menu shortcuts, existing image menu keyboard actions and Quick Notes Browse and timestamp menu focus and dismissal in attached and native modes.
3. Resume paired Recovery using fresh disposable profiles when foreground capture is available. Reuse the exact stable artifact and scoped fixture from the [native receipt](evidence/visual/data-health/README.md#gpui-reset-after-publication-ordering-fix) while it applies. Verify Restore and the stock comparator, then update [PARITY_MATRIX.md](PARITY_MATRIX.md).

## Active blockers and evidence gaps

- Note Save Conflict uses pinned Windows relocation and no-clobber publication. The exact named backup can be recovered manually after interruption. Automatic crash recovery, paired native dialog behavior and visual equivalence remain open.
- Windows Computer Use reported `foreground window did not report a process id` after GPUI Reset had applied. A refreshed handle and explicit activation in a separate Restore profile encountered the same error. Remaining Recovery Restore, paired stock behavior and matched visuals are open.
- The broader migration retains GUI-specific native and visual evidence gaps listed in [PARITY_MATRIX.md](PARITY_MATRIX.md) and feature records.
- Do not claim formal acceptance from implemented code or automated tests alone.

## Continuation

At startup, follow [the mandatory resumption sequence](../../CODEX_KICKSTART_GPUI_UI_PARITY.md#mandatory-startup-and-resumption), then use [EXECUTION.md](EXECUTION.md), [USER_PRIORITIES.md](USER_PRIORITIES.md), [PARITY_MATRIX.md](PARITY_MATRIX.md), [VALIDATION_LOG.md](VALIDATION_LOG.md), and [DECISIONS.md](DECISIONS.md). Preserve the existing branch, working changes, egui fallback, and full original acceptance criteria. The previous detailed continuation log is retained in [PROGRESS-history.md](archive/PROGRESS-history.md).

For Note Conflict native replay, set `ML_NOTES_DIR` in the launched child's environment to its synthetic profile's `notes` directory. The ordinary default resolves beside the executable. Test with the case-variant `alpha.MD` fixture and confirm that lowercase `alpha.md` resolves to the same path before launching.
