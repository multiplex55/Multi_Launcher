# GPUI parity status

## Current checkpoint

- Branch: `feat/gpui-ui-parity`
- Latest source checkpoint: `aa5c681432a8cf8cacfcd7774ac6285cf1819eeb` (`fix(recovery): authorize pending replacements before publication`).
- GitLab verified the latest evidence checkpoint `36d9700e31e483b9bf5baefaa090b64da15bb928`. The Recovery source push reached GitLab and asked for browser authentication on GitHub. At the evidence checkpoint, `origin` reported only its GitLab push URL. An independent read-only check of the GitHub alias required credentials. Its last confirmed SHA was `71a088b657b0ae7df821f1d94a3f688221bd9992`. Preserve the current remote configuration.
- The stable launcher built successfully from the Recovery source checkpoint. The next source batch is G12/P0.09 Note Editor menus.

## Active work

G12/P0.09 Note Editor menus. The stock Ctrl+. source-menu shortcut in Edit and Split now uses the existing owner, menu and selection checks. [Both focused launcher tests passed](VALIDATION_LOG.md#p009-note-editor-source-menu-ctrl).

G06/P0.14 Recovery passed [80 focused Windows tests and current-artifact GPUI Bookmarks Reset](VALIDATION_LOG.md#p014-recovery-publication-after-authorization). The disposable next launch consumed the exact descriptor, preserved the original bytes and left Actions byte-identical.

## Immediate next actions

1. Reconcile the Note Editor Insert Link, Link New Note, Save Conflict and Convert Plain Links rows against current source and choose the next actionable child package.
2. Batch paired verification for source menu shortcuts, existing image menu keyboard actions and Quick Notes Browse and timestamp menu focus and dismissal in attached and native modes.
3. Resume paired Recovery using fresh disposable profiles when foreground capture is available. Reuse the exact stable artifact and scoped fixture from the [native receipt](evidence/visual/data-health/README.md#gpui-reset-after-publication-ordering-fix) while it applies. Verify Restore and the stock comparator, then update [PARITY_MATRIX.md](PARITY_MATRIX.md).

## Active blockers and evidence gaps

- Windows Computer Use reported `foreground window did not report a process id` after GPUI Reset had applied. A refreshed handle and explicit activation in a separate Restore profile encountered the same error. Remaining Recovery Restore, paired stock behavior and matched visuals are open.
- The broader migration retains GUI-specific native and visual evidence gaps listed in [PARITY_MATRIX.md](PARITY_MATRIX.md) and feature records.
- Do not claim formal acceptance from implemented code or automated tests alone.

## Continuation

At startup, follow [the mandatory resumption sequence](../../CODEX_KICKSTART_GPUI_UI_PARITY.md#mandatory-startup-and-resumption), then use [EXECUTION.md](EXECUTION.md), [USER_PRIORITIES.md](USER_PRIORITIES.md), [PARITY_MATRIX.md](PARITY_MATRIX.md), [VALIDATION_LOG.md](VALIDATION_LOG.md), and [DECISIONS.md](DECISIONS.md). Preserve the existing branch, working changes, egui fallback, and full original acceptance criteria. The previous detailed continuation log is retained in [PROGRESS-history.md](archive/PROGRESS-history.md).
