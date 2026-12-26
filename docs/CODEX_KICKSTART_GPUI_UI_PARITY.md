# Codex Kickstart: complete Multi Launcher GPUI UI parity

The [master goal](CODEX_GOAL_GPUI_UI_PARITY.md) remains the unmodified product
scope and final-acceptance authority. Follow [root instructions](../AGENTS.md),
the [shared execution policy](plans/gpui-ui-parity/EXECUTION.md), the
[egui replication directive](plans/gpui-ui-parity/EXECUTION_DIRECTIVE.md),
[user priorities](plans/gpui-ui-parity/USER_PRIORITIES.md), and applicable
[Windowing contract](plans/gpui-ui-parity/DAILY_DRIVER_WINDOWING.md).

## Mandatory startup and resumption

Follow [role-specific startup and recovery](plans/gpui-ui-parity/EXECUTION.md#mandatory-startup-and-resumption)
on every start, resume, handoff, compaction or interruption. Resume from the
current [STATUS.md](plans/gpui-ui-parity/STATUS.md) on the existing migration
branch. STATUS, reconciled with the actual checkout, is the shared Codex and
OpenCode continuation point; this Kickstart and other historical wrappers do
not carry a current checkpoint or replace it.

The coordinator reconciles Git state, upstream, active ownership, builds and
native sessions before scheduling work. On a transferred checkout, reconcile
the existing branch and recorded SHA without replacing newer work with an old
snapshot. At a cold start, check the effective Codex configuration, trust,
roles, permissions and runtime support; preserve Codex and OpenCode settings
separately. Workers follow their assigned handoff and leave global
reprioritization and Git to the coordinator.

## Continue the existing goal

This program is already initialized. Do not recreate its branch, baseline,
inventory, implementation plan or completed work. Use STATUS and the
[goal register](plans/gpui-ui-parity/GOAL_REGISTER.md) to select the current
eligible work; use the matrix, blockers, evidence and relevant source only as
needed. The goal's no-selector egui default, one-engine/two-frontend boundary,
full egui fallback, native/visual requirements and original G00–G26 acceptance
remain in force. A successful build or implemented interface is not by itself
acceptance.

Use an approved handoff where it covers the current source, invariants and
checks. Assign one owner per bounded package, preserve required review, and
report actual test/native/visual evidence separately. Keep outstanding native
verification open and continue safe independent work. Do not restart completed
milestones or repeat unchanged checks.

## Codex-specific configuration

Use the Codex configuration and effective runtime for Codex work; do not copy
OpenCode model settings or assume a file reread changes the active session.
Verify supported roles, models, reasoning, trusted configuration and overrides
at cold start or after a relevant configuration change. See the
[Codex routing policy](../AGENTS.md#agent-orchestration-and-escalation) and
[configured role routing](plans/gpui-ui-parity/EXECUTION_STRATEGY.md#balanced-agent-allocation).
Historical model tables and resume snapshots are reference only.

For the active checkpoint, toolchain, exact next action, pending native replay,
and evidence, consult [STATUS.md](plans/gpui-ui-parity/STATUS.md). Follow the
shared [verification and checkpoint policy](plans/gpui-ui-parity/EXECUTION.md#verification-and-checkpoints);
do not impose a historical full-suite or candidate cycle unless current scope
or evidence requires it.
