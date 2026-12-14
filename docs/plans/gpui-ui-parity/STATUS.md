# GPUI parity status

## Current checkpoint

- Branch: `feat/gpui-ui-parity`
- Committed HEAD: `28f2a258bd365078953434d029a4aa06dfaacf20` (`fix(data): retire unacknowledged Recovery staging safely`)
- Working tree: Recovery integration changes are present in `src/gpui_frontend.rs`, `src/gpui_frontend/data_health_host.rs`, and `src/gpui_frontend/data_health_host/recovery.rs`. The Recovery validation receipt is also present in `VALIDATION_LOG.md`.
- Remote: GitLab `origin` is authoritative. GitHub `github` remains configured but inactive. Confirm remote SHA after the checkpoint push.

## Active work

G06/P0.14 Recovery. The shared checked staging receipt passed 22 scoped Windows library cases. The GPUI integration receipt passed 15 scoped launcher cases and independent review confirmed the cleanup bypass is closed. Recovery integration is present in the working tree. Additional paired disposable-profile screenshots and next-launch store outcomes have been recovered and await reconciliation into the validation and matrix records. Keep confirmation, cancellation, shutdown fencing and next-launch Restore/Reset criteria open until that evidence is reviewed and recorded. See [Recovery criteria](gui/data-recovery-confirmation.md).

## Immediate next actions

1. Reconcile the existing GPUI Recovery changes with the committed shared staging API. Preserve exact descriptor/file identity and restart-permit ownership.
2. Reconcile the recovered paired disposable-profile screenshots and store outcomes, then close only the Recovery criteria they substantiate. Run any remaining confirmation, exact acknowledgment, cancellation or shutdown scenario that lacks evidence.
3. Update the affected [parity rows](PARITY_MATRIX.md), append concise receipts to [VALIDATION_LOG.md](VALIDATION_LOG.md), commit the coherent Recovery checkpoint, push once to `origin`, and verify its branch SHA.
4. Continue the highest-priority independently actionable GUI-family work under [user priorities](USER_PRIORITIES.md), with Notes menus and daily-driver gaps early in the schedule.

## Active blockers and evidence gaps

- Recovered paired Recovery screenshots and disposable next-launch store outcomes still need criterion-by-criterion review and recording before related rows can advance.
- The broader migration retains GUI-specific native and visual evidence gaps listed in [PARITY_MATRIX.md](PARITY_MATRIX.md) and feature records.
- Do not claim formal acceptance from implemented code or automated tests alone.

## Continuation

At startup, follow [the mandatory resumption sequence](../../CODEX_KICKSTART_GPUI_UI_PARITY.md#mandatory-startup-and-resumption), then use [EXECUTION.md](EXECUTION.md), [USER_PRIORITIES.md](USER_PRIORITIES.md), [PARITY_MATRIX.md](PARITY_MATRIX.md), [VALIDATION_LOG.md](VALIDATION_LOG.md), and [DECISIONS.md](DECISIONS.md). Preserve the existing branch, working changes, egui fallback, and full original acceptance criteria. The previous detailed continuation log is retained in [PROGRESS-history.md](archive/PROGRESS-history.md).
