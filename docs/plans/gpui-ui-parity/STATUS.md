# GPUI parity status

## Current checkpoint

- Branch: `feat/gpui-ui-parity`
- Launcher key ownership `75514d761ecd3fce40cde2fb392e8b436965c0a4` and Notes Settings `b8a269b7a3e16b2aba965c656f36201154e9801f` were pushed and verified on GitLab. They follow Note Save Conflict `f670b109` and the Note Editor shortcut `fc1512de`.
- Latest committed HEAD `d11fece16e72a5f6cc7846ab8b1a735c64817534` (Clipboard Modify factory reset) and Calculation Pad Reference `301fb39a28b256abe3fdf9d9787181475781d206` were pushed and verified on GitLab.
- At the latest evidence and Notes checkpoints, `origin` reported only its GitLab push URL. A separate read-only check of the GitHub alias required credentials. GitHub last confirmed `71a088b657b0ae7df821f1d94a3f688221bd9992`. Preserve the current remote configuration.
- The stable native artifact built from Recovery source `aa5c681432a8cf8cacfcd7774ac6285cf1819eeb`. The native Reset receipt is committed at `36d9700e31e483b9bf5baefaa090b64da15bb928`.

## Active work

G15/P0.11 [Calculation Pad Examples & Reference](gui/calculation-pad-reference.md) passed the scoped shared and launcher tests. The native `d11fece1` replay then faulted at the Tools opener. Windows Application Error recorded `ucrtbase.dll` with exception `0xc0000409` for the owned process. Source review found repeated default label IDs with accessibility enabled. Fix first-paint IDs, rebuild the stable launcher, and require a native open before using that artifact as evidence of a working companion.

G13/P0.07 Clipboard Modify Settings now has a confirmed factory reset and exact timestamped backup. Six shared store tests and the grouped launcher checks passed. Native Settings interaction remains open.

G12/P0.09 Notes Settings and G05/P0.12 Search key ownership passed grouped focused checks. Ordinary Left and Right in an empty Grid reach the input caret, while populated Grid boundaries and physical keypad navigation remain owned by Search.

G06/P0.14 Recovery passed [80 focused Windows tests and current-artifact GPUI Bookmarks Reset](VALIDATION_LOG.md#p014-recovery-publication-after-authorization). The disposable next launch consumed the exact descriptor, preserved the original bytes and left Actions byte-identical.

## Immediate next actions

1. Verify the Reference accessibility fix in focused tests and on a disposable native launch. Preserve the uncommitted Dependency Explorer work and resume it after the isolated Reference checkpoint.
2. When native control is available, batch Reference and Clipboard Settings replay with Notes conflict and settings, source menus, existing image menu and Quick Notes focus and dismissal.
3. Resume paired Recovery using fresh disposable profiles when foreground capture is available. Reuse the exact stable artifact and scoped fixture from the [native receipt](evidence/visual/data-health/README.md#gpui-reset-after-publication-ordering-fix) while it applies. Verify Restore and the stock comparator, then update [PARITY_MATRIX.md](PARITY_MATRIX.md).

## Active blockers and evidence gaps

- Note Save Conflict uses pinned Windows relocation and no-clobber publication. The exact named backup can be recovered manually after interruption. Automatic crash recovery, paired native dialog behavior and visual equivalence remain open.
- Windows Computer Use reported `foreground window did not report a process id` after GPUI Reset had applied. A refreshed handle and explicit activation in a separate Restore profile encountered the same error. Remaining Recovery Restore, paired stock behavior and matched visuals are open.
- The diagnostic Reference relaunch stayed alive but reproduced the foreground process-ID failure before any interaction, so it supplied no Rust stack. The original launch did reach the Tools opener and generated a recorded application fault.
- The broader migration retains GUI-specific native and visual evidence gaps listed in [PARITY_MATRIX.md](PARITY_MATRIX.md) and feature records.
- Do not claim formal acceptance from implemented code or automated tests alone.

## Continuation

At startup, follow [the mandatory resumption sequence](../../CODEX_KICKSTART_GPUI_UI_PARITY.md#mandatory-startup-and-resumption), then use [EXECUTION.md](EXECUTION.md), [USER_PRIORITIES.md](USER_PRIORITIES.md), [PARITY_MATRIX.md](PARITY_MATRIX.md), [VALIDATION_LOG.md](VALIDATION_LOG.md), and [DECISIONS.md](DECISIONS.md). Preserve the existing branch, working changes, egui fallback, and full original acceptance criteria. The previous detailed continuation log is retained in [PROGRESS-history.md](archive/PROGRESS-history.md).

For Note Conflict native replay, set `ML_NOTES_DIR` in the launched child's environment to its synthetic profile's `notes` directory. The ordinary default resolves beside the executable. Test with the case-variant `alpha.MD` fixture and confirm that lowercase `alpha.md` resolves to the same path before launching.

Dependency Explorer is temporarily isolated while verifying Reference. The owner saved the exact wiring patch and the new module draft as `multi-launcher-g15-dependency-d11fece1.patch` and `multi-launcher-g15-dependency-d11fece1.rs.draft` in the Windows temporary directory. The patch passed `git apply --check`. Reapply it and restore the draft only once the Reference test and stable build source are frozen.
