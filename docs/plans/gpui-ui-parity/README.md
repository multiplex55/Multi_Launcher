# GPUI UI parity program index

## Current state

Read and follow the current [Execution contract](EXECUTION.md) before planning, implementing, reviewing, verifying, or resuming migration work.

Execution is on `feat/gpui-ui-parity`. The G00-A baseline checkpoint is `3e67f7396f127d6dcb7bec432e9bb1684e9e6ae3`, pushed to `origin/feat/gpui-ui-parity`. The planning reference and execution parent are recorded separately in [Source baseline](SOURCE_BASELINE.md).

Use [STATUS.md](STATUS.md) for the current continuation point and [PARITY_MATRIX.md](PARITY_MATRIX.md) for current feature and acceptance status. [Checkpoints](CHECKPOINTS.md) and [VALIDATION_LOG.md](VALIDATION_LOG.md) retain detailed evidence.

## Contracts and work

- [Master Goal](../../CODEX_GOAL_GPUI_UI_PARITY.md) and [complete user requirements](REQUIREMENTS.md).
- [User Priorities](USER_PRIORITIES.md) and [Daily-Driver Windowing](DAILY_DRIVER_WINDOWING.md).
- [Execution contract](EXECUTION.md), [Kickstart](../../CODEX_KICKSTART_GPUI_UI_PARITY.md), and [original execution strategy](EXECUTION_STRATEGY.md).
- [Goal register](GOAL_REGISTER.md): all 27 initial goal packets and dependency order.
- [Source baseline](SOURCE_BASELINE.md) and [provisional discovery inventory](GUI_INVENTORY.md).
- [Frontend selection](FRONTEND_SELECTION.md), [core contracts](CORE_CONTRACTS.md), [design system](DESIGN_SYSTEM.md), and [component mapping](COMPONENT_MAPPING.md).
- [Validation strategy](VALIDATION_STRATEGY.md), [performance](PERFORMANCE.md), and [documentation protocol](DOCUMENTATION_PROTOCOL.md).

## Execution records

- [Status](STATUS.md), [parity matrix](PARITY_MATRIX.md), [validation log](VALIDATION_LOG.md), and [archived progress](archive/PROGRESS-history.md).
- [Evidence index](EVIDENCE_INDEX.md) provides targeted lookup without loading the full historical logs.
- [Known issues](KNOWN_ISSUES.md), [decisions](DECISIONS.md), [blockers](BLOCKERS.md), [checkpoints](CHECKPOINTS.md).
- [Final acceptance](FINAL_ACCEPTANCE.md).

## Record ownership

- [STATUS.md](STATUS.md) is the concise cross-environment continuation handoff; the prior full narrative is in the dated [status archive](archive/STATUS-2026-12-17.md).
- [PARITY_MATRIX.md](PARITY_MATRIX.md) tracks per-interface acceptance. [PLUGIN_MATURITY_REGISTER.md](PLUGIN_MATURITY_REGISTER.md), [DAILY_DRIVER_READINESS.md](DAILY_DRIVER_READINESS.md), and [GOAL_REGISTER.md](GOAL_REGISTER.md) retain their distinct maturity, daily-driver readiness, and goal/dependency views. They are complementary registers, not a replacement status narrative.
- [CHECKPOINTS.md](CHECKPOINTS.md) and [VALIDATION_LOG.md](VALIDATION_LOG.md) remain the detailed historical implementation and verification records. The evidence index points into them; it does not replace or summarize away receipts.

## Record templates

- [GUI specification](templates/GUI_SPEC.md).
- [Checkpoint implementation packet](templates/CHECKPOINT_PACKET.md).
- [Evidence](templates/EVIDENCE_RECORD.md).
- [Review](templates/REVIEW_RECORD.md).
- [Continuation](templates/CONTINUATION_RECORD.md).

Create substantive gui/, evidence/ and reviews/ files during execution. The source discovery seeds are not a completed runtime inventory.
