# GPUI parity execution

This is the active execution contract for the continuing GPUI migration. The original goal and acceptance remain in [the master goal](../../CODEX_GOAL_GPUI_UI_PARITY.md), governed by the [execution directive](EXECUTION_DIRECTIVE.md). Keep egui as the reference frontend and preserve the shared canonical engine and selectable egui fallback.

## Order and ownership

1. Resume the highest-priority verified continuation point in [STATUS.md](STATUS.md). Keep environment-limited criteria open and continue unaffected work.
2. Address independently actionable P0 and P1 daily-driver gaps. Prioritize Notes and Quick Notes context menus, Launcher/Search, keyboard and focus behavior, Calculation Pad, Settings, MultiManager, Dashboard and common workflows according to [USER_PRIORITIES.md](USER_PRIORITIES.md).
3. Advance remaining P2 and P3 GUI families, then deferred Clipboard History and Radial interfaces.
4. Reconcile all original requirements and complete G25/G26 final acceptance.

For each GUI family, inspect the full egui source and reproduce applicable controls, layout, labels, menus, child interfaces, workflows, keyboard and pointer behavior, focus, persistence, cancellation, errors, undo/redo and supported window modes. A registered command or partial preview does not establish GUI parity. Keep each GUI's implementation, functional verification, native verification, visual comparison and formal acceptance status distinct.

Use the configured named roles in `.codex/agents` and `.codex/config.toml`. Assign substantial work to one owner with explicit files, relevant reference implementation, concrete remaining gaps and scoped checks. Parallelize only independent source ownership. Establish shared contracts before parallel consumers. The orchestrator owns shared integration, Git, heavy Cargo operations, native desktop coordination and final acceptance reconciliation. Keep no more than six concurrent subagents, one heavy Cargo process and one native desktop controller.

## Checkpoints and verification

Group related lower-risk implementation before expensive linked builds. Prefer scoped Nextest filters and reuse valid linked artifacts. Verify destructive operations, persistence, recovery, unsafe code, native input authority, capture ownership and lifecycle changes immediately at their owning boundary. Batch paired Windows captures after integration and compare representative matched states using the established 1516 × 937 baseline, fixtures, theme and DPI where applicable. If Computer Use cannot perform an action, make one bounded diagnosis, record the limitation and continue independent work.

After each coherent checkpoint, update the affected rows in [PARITY_MATRIX.md](PARITY_MATRIX.md), append concise actual verification results to [VALIDATION_LOG.md](VALIDATION_LOG.md), commit and attempt `git push origin HEAD`. Check the branch SHA separately against the GitLab and GitHub push URLs according to [AGENTS.md](../../../AGENTS.md#best-effort-push-after-commits) and record partial failures by provider. Do not claim acceptance when required native, visual or functional evidence remains pending. Derive progress from the underlying parity rows rather than maintaining duplicate totals.

## Tracking authority

- [STATUS.md](STATUS.md) is the single current continuation point.
- [PARITY_MATRIX.md](PARITY_MATRIX.md) is the primary completion and acceptance register.
- [VALIDATION_LOG.md](VALIDATION_LOG.md) contains concise, append-only verification receipts.
- [DECISIONS.md](DECISIONS.md) records significant architectural decisions and explicit exceptions.
- [USER_PRIORITIES.md](USER_PRIORITIES.md), GUI specifications, goal packets and the final acceptance contract preserve priority, ownership and feature detail.
- [EXECUTION_STRATEGY.md](EXECUTION_STRATEGY.md) and other historical registers remain reference material where linked. They do not supersede the current status or matrix.

## MUX migration checkpoint

The current execution stops at the user-requested migration checkpoint with the original GPUI goal and acceptance unfinished. Resume only when directed on MUX. Use the existing `feat/gpui-ui-parity` branch and [STATUS.md](STATUS.md) for the exact next batch and machine setup. Start from the verified GitLab checkpoint and confirm the intended GitLab and GitHub destinations independently under the existing push policy. Rebuild only the stable Windows artifacts and scoped tests needed for the next batch. Temporary profiles, build products, credentials and desktop state belong to the local machine.
