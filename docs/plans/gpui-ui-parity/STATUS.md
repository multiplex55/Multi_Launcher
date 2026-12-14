# GPUI parity status

## Current checkpoint

- Branch: `feat/gpui-ui-parity`
- Recovery source checkpoint follows `4525be746333dabbbb393eb24c1016418548a65a` (`docs(git): restore dual-provider checkpoint pushes`).
- GitLab accepted and verified `4525be74`. GitHub rejected HTTPS authentication and separately verified at `71a088b657b0ae7df821f1d94a3f688221bd9992`. The branch tracks `origin/feat/gpui-ui-parity`.
- Recovery source and the scoped Windows automated receipt are ready. Native acceptance uses the stable production build of this source.

## Active work

G06/P0.14 Recovery now prepares and authorizes the exact request before atomically replacing the pending descriptor, with the restart permit held through the terminal result. Independent review confirmed cancellation preserves a previous pending action and uncertain completion retains the restart fence. [Eighty focused Windows tests passed](VALIDATION_LOG.md#p014-recovery-publication-after-authorization). [Recovered Windows evidence](evidence/visual/data-health/README.md#recovered-windows-bookmarks-staging-and-startup-evidence) records first staging and apply for disposable Bookmarks Reset and Restore on the previous implementation.

## Immediate next actions

1. Build the stable launcher and verify next-launch Reset and Restore on matched disposable profiles. Record the executable hash and the checked file outcomes.
2. Reconcile the affected [parity rows](PARITY_MATRIX.md), append the native receipt, then commit and synchronize through `origin` with per-provider verification.
3. Begin the G12 menu batch with the missing stock Ctrl+. source-menu shortcut in Note Editor Edit and Split. Reuse the current menu and owner checks. Verify the existing image menu keyboard path and Quick Notes Browse and timestamp menu focus and dismissal in paired attached and native runs.

## Active blockers and evidence gaps

- Native replay of the revised publication path and matched Recovery visuals remain open.
- The broader migration retains GUI-specific native and visual evidence gaps listed in [PARITY_MATRIX.md](PARITY_MATRIX.md) and feature records.
- Do not claim formal acceptance from implemented code or automated tests alone.

## Continuation

At startup, follow [the mandatory resumption sequence](../../CODEX_KICKSTART_GPUI_UI_PARITY.md#mandatory-startup-and-resumption), then use [EXECUTION.md](EXECUTION.md), [USER_PRIORITIES.md](USER_PRIORITIES.md), [PARITY_MATRIX.md](PARITY_MATRIX.md), [VALIDATION_LOG.md](VALIDATION_LOG.md), and [DECISIONS.md](DECISIONS.md). Preserve the existing branch, working changes, egui fallback, and full original acceptance criteria. The previous detailed continuation log is retained in [PROGRESS-history.md](archive/PROGRESS-history.md).
