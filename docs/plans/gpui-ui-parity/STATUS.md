# GPUI parity status

## Current checkpoint

- Branch: `feat/gpui-ui-parity`
- Latest source checkpoint `f670b1099baca96467933bfe229a0dcef63cd5cf` (`fix(notes): preserve checked first-save conflict decisions`) was pushed and verified on GitLab. The Note Editor shortcut checkpoint is `fc1512de`.
- At the latest evidence and Notes checkpoints, `origin` reported only its GitLab push URL. A separate read-only check of the GitHub alias required credentials. GitHub last confirmed `71a088b657b0ae7df821f1d94a3f688221bd9992`. Preserve the current remote configuration.
- The stable native artifact built from Recovery source `aa5c681432a8cf8cacfcd7774ac6285cf1819eeb`. The native Reset receipt is committed at `36d9700e31e483b9bf5baefaa090b64da15bb928`.

## Active work

G12/P0.09 [Note Save Conflict](gui/note-save-conflict.md) now offers the stock three choices in GPUI for a pathless first save encountering an unindexed case-variant target. Twenty library and twelve launcher tests passed. Next, expose the stock save-on-close, confirm-discard and always-overwrite settings and propagate acknowledged changes to current and future GPUI Note Editors.

G06/P0.14 Recovery passed [80 focused Windows tests and current-artifact GPUI Bookmarks Reset](VALIDATION_LOG.md#p014-recovery-publication-after-authorization). The disposable next launch consumed the exact descriptor, preserved the original bytes and left Actions byte-identical.

## Immediate next actions

1. Extend the checked GPUI Notes Settings draft, save and acknowledgment path for the three save policies. Update current and future Note Editors from the same acknowledged settings. Run scoped persistence and launcher checks before a coherent checkpoint.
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
