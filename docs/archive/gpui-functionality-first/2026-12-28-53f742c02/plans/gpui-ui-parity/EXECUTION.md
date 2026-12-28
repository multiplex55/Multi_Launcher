# GPUI parity execution

This is the operational policy for the continuing migration. The [master goal](../../CODEX_GOAL_GPUI_UI_PARITY.md), [egui replication directive](EXECUTION_DIRECTIVE.md), [goal register](GOAL_REGISTER.md) and [final acceptance](FINAL_ACCEPTANCE.md) retain all G00–G26 scope, dependencies and gates. Follow [AGENTS.md](../../../AGENTS.md), applicable nested instructions and the [windowing contract](DAILY_DRIVER_WINDOWING.md). Preserve the existing migration branch, work, shared canonical engine, ordinary egui launch and selectable fallback.

## Mandatory startup and resumption

Use this procedure for either Codex or OpenCode, every start/resume, and after
compaction or interruption. Resume the existing goal from [STATUS.md](STATUS.md),
which is the single current continuation point across environments. Reconcile
its current state with the checkout and latest actual work; do not resume from
stale checkpoint snapshots or from a kickstart/model wrapper. The wrappers are
entry points, not competing state records. Keep the canonical
[master goal](../../CODEX_GOAL_GPUI_UI_PARITY.md), [priorities](USER_PRIORITIES.md),
and applicable acceptance contracts controlling.

- **Coordinator, every start/resume.** Reconcile STATUS with `git status -sb`,
  `git rev-parse HEAD`, index, working tree, untracked changes and active
  ownership. Check `git remote -v`, `git remote get-url --push --all origin`,
  and `git branch -vv`; preserve user work and remote configuration. Verify
  outstanding workers, writes, builds and native sessions before scheduling
  work. Report missing or ambiguous GitLab destinations; use the
  [repository push procedure](../../../AGENTS.md#best-effort-push-after-commits).
- **Transferred checkout or new machine.** Fetch the existing migration branch
  from GitLab through `origin`, then reconcile STATUS, its checkpoint and the
  supplied handoff against the actual branch. Fast-forward only when safe and
  applicable; never reset or replace newer/user work with an older snapshot.
  Verify the exact local SHA. At transfer, check the local Rust/Cargo, SDK,
  compiler/linker, applicable Clang/LLVM and native prerequisites before
  relying on builds or replay. Record real readback; reuse these checks for
  warm handoffs unless the environment changed.
- **Cold start or missing context.** Read root and applicable nested
  instructions, STATUS, the canonical goal and this policy. Inspect the
  active environment's current configuration and runtime overrides: Codex
  `.codex/config.toml` and applicable `.codex/agents/*.toml`, or OpenCode
  project config, agent definitions and registered commands. Confirm effective
  model/role/permission capabilities where available; preserve separate
  Codex/OpenCode settings and do not infer runtime state from historical
  configuration receipts. Load priorities, Windowing, current matrix rows,
  blockers, relevant evidence and source only as needed for the next eligible
  work. The [Codex Kickstart](../../CODEX_KICKSTART_GPUI_UI_PARITY.md) and
  [OpenCode Kickstart](../../OPENCODE_KICKSTART_GPUI_PARITY.md) are
  environment-specific entry points.
- **Warm continuation.** Continue the next action in STATUS using its current
  handoff and evidence. Refresh only instructions, ownership, source or checks
  that changed or are missing. Do not replay unaffected discovery or replace
  current state with an old wrapper's checkpoint, model, priority or backlog.
  Recover missing context through the cold-start path only where needed.
- **Assigned worker or reviewer.** Follow root/nested instructions, this policy,
  the assigned handoff and only applicable contracts (including Windowing for
  native interfaces). Inspect its snapshot, owned paths, source, tests,
  acceptance and supplied receipts. Report conflicts to the coordinator.
  Global Git reconciliation, reprioritization, shared resources and acceptance
  remain coordinator responsibilities.

## Order and ownership

Resume the highest eligible continuation in [STATUS.md](STATUS.md) using [USER_PRIORITIES.md](USER_PRIORITIES.md). Address actionable P0/P1 daily-driver gaps, then P2/P3 families and deferred Clipboard History and Radial interfaces. Record dependency-driven departures. Keep environment-limited criteria open and continue independent work through G25/G26. The [directive](EXECUTION_DIRECTIVE.md) governs full egui source coverage, controls, children, behavior, appearance and supported modes.

The coordinator selects priorities, routes work, settles dependencies and ownership, schedules shared resources, controls the Windows desktop, decides final acceptance and owns Git integration and publication. Delegate substantive investigation, implementation, regression tests and failure diagnosis, verification preparation, evidence analysis and documentation drafts. Rely on returned findings unless a material risk, contradiction or review finding needs follow-up. Collect real results and inspect the integrated diff. Limit direct source edits to trivial integration unless a verified delegation blocker is recorded.

Assign one bounded milestone per owner, typically grouping three to six related corrections with shared context when safe. Include exact files, source references, invariants, exclusions, done criteria and checks. Retain the owner through fixes and scoped verification. Reuse approved plans and previous discovery. Use the configured planner for material architectural decisions or unresolved dependencies and independent review at coherent checkpoints, earlier for risk or required gates. A minor correction can reuse the same handoff and reviewer. Preserve every required review. See [role routing](EXECUTION_STRATEGY.md#balanced-agent-allocation).

Run only useful, independent packages in parallel, with disjoint files and component ownership. Serialize overlapping work and establish shared contracts first. Respect the active environment’s concurrency limit (four concurrent subagent threads for Codex). Keep one heavy Cargo process and one native desktop controller. Keep build inputs stable. Do not start agents just to confirm availability or fill compile time.

## Verification and checkpoints

Use the [verification guidance](EXECUTION_STRATEGY.md#grouped-verification-refinement-and-acceptance) and [validation contract](VALIDATION_STRATEGY.md). Group related low-risk work for expensive links, use scoped Nextest filters with nonzero intended selection and reuse applicable artifacts. Verify destructive effects, persistence, recovery, unsafe code, input authority, capture and lifecycle at their owning boundary immediately. Preserve all required native, visual, accessibility and release gates, matched paired Windows fixtures and the 1516 × 937 baseline where applicable. Diagnose controller failures once within scope, record limitations and continue eligible work. Keep implementation, functional checks, native checks, visual comparison and acceptance distinct.

At each coherent checkpoint, update affected [matrix rows](PARITY_MATRIX.md), append actual evidence to [VALIDATION_LOG.md](VALIDATION_LOG.md) and refresh the compact [continuation](STATUS.md). Use [the documentation protocol](DOCUMENTATION_PROTOCOL.md) for supporting records. Commit coherent work, separating execution policy from product changes. Immediately after every successful commit, push only the current development branch to configured GitLab and verify the remote SHA using the [repository procedure](../../../AGENTS.md#best-effort-push-after-commits). Record the outcome, preserve local commits and continue autonomously after a push failure. Suspend only for user direction, an execution limit or a genuine blocker exhausting independent work.

## Efficiency measurement

Optimize verified, accepted functionality per measured percentage point of subscription allowance. Elapsed time is secondary. Use existing checkpoint receipts to relate outcomes and evidence to role/model allocation, rework, escalations, initialization and compaction. Include cached and uncached input, output and reasoning tokens when available. Compare like-for-like measured intervals only, accounting for shared usage and rolling windows. Identify missing attribution or samples explicitly. Never infer subscription consumption from token prices or raw token totals.

Treat a 20–30% coordinator share as an experimental diagnostic range, never a quota. Investigate avoidable workload against [observations](EXECUTION_STRATEGY.md#record-progress-and-coordinate-ownership) and accepted outcomes. Keep safety and checks intact when attribution is unavailable. Avoid separate usage ledgers.
