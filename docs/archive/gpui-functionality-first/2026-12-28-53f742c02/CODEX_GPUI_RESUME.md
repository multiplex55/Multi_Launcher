# Resume Existing GPUI Goal — Full Agent Restart and Usage-Efficiency-First Strategy

> **Current-status entry point.** This file retains its historical path for
> existing links. Its former model assignments, branch/checkpoint SHAs,
> priorities, queue, and next-action snapshot are superseded. Do not resume from
> those snapshots. For every environment, use current
> [STATUS.md](plans/gpui-ui-parity/STATUS.md) reconciled with the actual
> checkout.

The [unchanged master goal](CODEX_GOAL_GPUI_UI_PARITY.md) retains complete
product scope and acceptance. Use the
[Codex Kickstart](CODEX_KICKSTART_GPUI_UI_PARITY.md),
[shared startup and execution policy](plans/gpui-ui-parity/EXECUTION.md),
[user priorities](plans/gpui-ui-parity/USER_PRIORITIES.md), and applicable
[Windowing contract](plans/gpui-ui-parity/DAILY_DRIVER_WINDOWING.md).

## 1. Current authority and continuation

`docs/plans/gpui-ui-parity/STATUS.md` is the sole current continuation record
shared by Codex and OpenCode. It identifies the current branch/checkpoint,
ownership, active work, pending checks, blockers and next action. Reconcile it
with the current branch, HEAD, index, working tree, untracked files and upstream
before continuing; an old recorded SHA never authorizes resetting newer work.
The goal, execution policy and acceptance records retain requirements, not live
checkpoint state.

## 2. Startup and environment configuration

Apply [mandatory startup and resumption](plans/gpui-ui-parity/EXECUTION.md#mandatory-startup-and-resumption)
on every start, resume, transfer, compaction or interruption. The coordinator
checks Git remotes/tracking and active worker, build and native ownership.
Transferred checkouts fetch the existing GitLab branch and reconcile its exact
state safely; they do not recreate the branch or substitute an older snapshot.

Configuration is environment-specific. For Codex, inspect the trusted current
`.codex/config.toml`, applicable agent definitions, runtime support and
overrides. For OpenCode, inspect its project configuration, agent definitions,
registered commands, permissions and effective runtime capabilities. Preserve
the two configurations separately. A file or historical receipt does not prove
the active session loaded a model, role, reasoning level, permission or service
tier. Do not alter configuration unless the active task authorizes it.

## 3. Product requirements and priorities

Keep the complete G00–G26 goal, full egui fallback, single shared engine,
ordinary egui startup default, user-data compatibility, daily-driver
requirements, native Windows behavior, accessibility, performance, lifecycle
and final acceptance. The [master goal](CODEX_GOAL_GPUI_UI_PARITY.md),
[Windowing contract](plans/gpui-ui-parity/DAILY_DRIVER_WINDOWING.md),
[priority order](plans/gpui-ui-parity/USER_PRIORITIES.md) and
[acceptance records](plans/gpui-ui-parity/FINAL_ACCEPTANCE.md) are controlling.
Use STATUS for whichever criteria and native scenarios are currently active;
never infer acceptance from implementation or tests alone.

## 4. Roles, verification and native evidence

Follow [configured role allocation](plans/gpui-ui-parity/EXECUTION_STRATEGY.md#balanced-agent-allocation)
and the Codex routing policy in
[AGENTS.md](../AGENTS.md#agent-orchestration-and-escalation). Reuse approved
handoffs and evidence. Keep one owner through related corrections; delegate
bounded work, review substantive/risky batches, and let the coordinator own
shared resources, integration and acceptance.

Use the scoped verification and checkpoint rules in
[EXECUTION.md](plans/gpui-ui-parity/EXECUTION.md#verification-and-checkpoints)
and the applicable [validation contract](plans/gpui-ui-parity/VALIDATION_STRATEGY.md).
Keep code, automated tests, native runtime, visual comparison and formal
acceptance distinct. If native access is unavailable, record the exact pending
scenario and continue safe independent work. For current native application
and paired fixture conventions, see
[Stable Windows test applications](plans/gpui-ui-parity/EXECUTION_DIRECTIVE.md#stable-windows-test-applications).

## 5. Git and continuation

The coordinator preserves the existing branch and user changes and follows the
[repository GitLab procedure](../AGENTS.md#best-effort-push-after-commits).
Push failures preserve local work and do not block safe implementation. After
each coherent checkpoint, update only its owned canonical status/evidence
records, keep pending acceptance truthful, and continue from STATUS unless its
current handoff defines a stop, approval gate or genuine blocker.
