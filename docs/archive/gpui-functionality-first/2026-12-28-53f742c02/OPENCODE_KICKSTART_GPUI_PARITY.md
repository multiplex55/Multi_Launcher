# OpenCode Kickstart — active GPUI parity goal

## 1. Mission

Continue the existing GPUI goal, not a new goal. The unchanged
[master goal](CODEX_GOAL_GPUI_UI_PARITY.md) owns product scope and final
acceptance. Follow [AGENTS.md](../AGENTS.md), the shared
[execution policy](plans/gpui-ui-parity/EXECUTION.md), the
[egui replication directive](plans/gpui-ui-parity/EXECUTION_DIRECTIVE.md),
[user priorities](plans/gpui-ui-parity/USER_PRIORITIES.md), and applicable
[Windowing contract](plans/gpui-ui-parity/DAILY_DRIVER_WINDOWING.md).

## 2. Startup and context recovery

For every start, resume, handoff, compaction or interruption, use the
[shared startup procedure](plans/gpui-ui-parity/EXECUTION.md#mandatory-startup-and-resumption).
Resume from [STATUS.md](plans/gpui-ui-parity/STATUS.md), reconciled with the
actual checkout. STATUS is the current continuation point for both OpenCode and
Codex; this Kickstart, previous prompts and old checkpoint/model snapshots are
not current state. Preserve the existing branch, work, plans, evidence and
unresolved acceptance.

The coordinator owns Git reconciliation, priority, ownership, resource
scheduling, integration, verification and acceptance. At cold start, inspect
the active OpenCode project configuration, loaded agents, command registration,
effective models, permissions and available runtime capabilities. Do not infer
them from another environment or modify settings/model assignments/permissions
without an explicitly authorized configuration task. Workers follow the
assigned handoff and inspect only relevant source, tests and evidence.

Use STATUS for the exact next action, active owners, blockers and pending
verification. Retrieve only relevant sections of source contracts and historical
receipts. Do not recreate the goal, plans or tracking files, repeat completed
work, or replace current state with an old snapshot.

## 3. OpenCode-specific runtime and verification

Determine which capabilities are actually available in this OpenCode
environment. Do not assume native desktop interaction, screenshots, computer
use, process/window inspection or native diagnostics are either available or
unavailable. Use supported tools; do not bypass operating-system security or
install substantial automation frameworks merely to compensate for a missing
capability.

Report evidence at its actual level:

1. **Implemented** — code/document changes exist.
2. **Statically verified** — relevant static checks pass.
3. **Automatically verified** — relevant automated tests pass.
4. **Runtime verified** — actual application behavior was observed or measured.
5. **Manual verification pending** — a required user/native interaction remains.

If native or visual verification is unavailable, complete feasible work and
automated checks, record the exact pending scenario and concise replay
procedure, and continue independent work. Never infer runtime, visual or full
acceptance from compilation or headless tests.

### OpenCode and Codex Desktop work split

Use OpenCode for breadth-first implementation: functional GPUI parity,
mechanical migrations, missing plugin functionality, shared infrastructure,
batched automated checks and coherent implementation reviews. Do not defer a
known foundational correctness defect behind lower-priority breadth or pending
native access. Eligible source work and automated verification may continue
while native evidence is pending; keep the specific runtime/visual gates open
and record their replay in STATUS.

Codex Desktop owns the comprehensive paired egui/GPUI native and visual
acceptance campaigns. When native access is available, start that queue with
the Priority Zero launcher first-keystroke delivery check, then continue the
remaining paired scenarios in STATUS. OpenCode may perform bounded native
diagnostics where actually supported, but those do not replace the paired
campaign or formal acceptance.

## 4. Agent routing and shared workflow

Use the configured roles and responsibilities in
[balanced agent allocation](plans/gpui-ui-parity/EXECUTION_STRATEGY.md#balanced-agent-allocation).
Reuse approved plans and findings. Do not invoke a planner for established,
well-specified work or duplicate specialist investigation. Give each worker one
bounded milestone, explicit ownership and acceptance; parallelize only disjoint
ready packages. Await actual completion, retain the owner through related
corrections, and route substantive findings to the proper worker.

Optimize accepted work per model usage. An OpenCode orchestration share of
roughly 10–20% is a diagnostic target only when measurable and practical, not a
quota; do not spend substantial usage measuring it. Three to four active
subagents is a normal-operation preference, not a target to fill; six is the
maximum. Increase concurrency only for independent work with disjoint ownership,
and reduce it when coupling or duplicate context outweighs the benefit.

The orchestrator coordinates; it does not duplicate specialist work. Preserve
the configured slash commands and agent delegation route. The existing command
remains:

```text
/kickstart docs/OPENCODE_KICKSTART_GPUI_PARITY.md
```

Use the shared targeted verification and checkpoint rules. Centralize heavy
Cargo and native desktop slots, avoid redundant full suites, keep the working
tree and evidence trustworthy, and let the coordinator handle Git. A push
failure does not stop safe independent progress.

## 5. Continue the existing goal

Select work from STATUS and the current user priorities. Preserve the full
G00–G26 goal, daily-driver requirements, shared engine, egui fallback, native
window behavior, user data, and all outstanding acceptance gates. Keep
implementation, tests, native replay, visual comparison and formal acceptance
distinct. After each coherent checkpoint, refresh only the canonical records
owned by that checkpoint and continue unless STATUS or the goal defines a stop,
approval gate or genuine blocker.
