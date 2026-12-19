# AGENTS.md

Repository-wide engineering rules. Current task and checked-out source define
scope and behavior. For GPUI parity, [EXECUTION](docs/plans/gpui-ui-parity/EXECUTION.md),
[egui directive](docs/plans/gpui-ui-parity/EXECUTION_DIRECTIVE.md), and
[documentation protocol](docs/plans/gpui-ui-parity/DOCUMENTATION_PROTOCOL.md)
govern migration operations and records.

## Authority and source of truth

Follow the current request and assigned handoff: objective, ownership,
invariants, exclusions, dependencies, tests and done criteria. Inspect relevant
source, callers, types, tests and existing changes first; reconcile actual
repository state, not historical assumptions. Report material conflicts.

For GPUI, [STATUS.md](docs/plans/gpui-ui-parity/STATUS.md) is the single current
continuation record across Codex and OpenCode. Resume from it, reconciled with
the checkout—not from old snapshots, kickstarts or model wrappers. Follow
[startup/resumption](docs/plans/gpui-ui-parity/EXECUTION.md#mandatory-startup-and-resumption)
and preserve the complete [master goal](docs/CODEX_GOAL_GPUI_UI_PARITY.md).

## Engineering and scope

- Prioritize correctness, clear ownership, types, testability, compatibility
  and maintainability. Fix root causes; reuse existing abstractions.
- Preserve behavior, APIs, commands, serialized/configured data, plugin
  semantics, hotkeys, Windows behavior and user data unless explicitly changed.
- Implement only assigned scope. Expand only for correctness, compilation,
  compatibility or completing the requested migration; report unrelated issues.
- Prefer explicit domain types, narrow interfaces and contextual errors. Avoid
  needless dependencies, recoverable-path panics and broad warning suppression.
  Avoid `unsafe`; narrowly document safety assumptions when required.
- Keep reusable domain behavior out of rendering code. Preserve GUI identity,
  focus, modal and lifecycle behavior. For Windows, respect handles, API errors,
  UI-thread responsiveness, DPI and multi-monitor placement; fix input/focus at
  its owner, not with duplicate hooks, polling, synthetic input or delays.
- In migrations, identify callers, migrate affected tests/integrations, remove
  obsolete paths when safe and search for stale bypasses.

## Planning and implementation

Substantial work needs a bounded approved plan. Handoffs identify the real
owner, objective, current facts, concrete paths/callers, changes, invariants,
non-goals, dependencies, tests, narrow verification, done criteria and genuine
uncertainties. Use the fewest useful milestones; do not pre-implement or debug
hypothetical failures during planning.

Implement one coherent milestone per owner. Confirm handoff/dependencies, make
the smallest complete change and add or migrate focused tests. Do not broaden
scope or weaken valid assertions. Serialize overlapping/shared writes; parallel
work requires disjoint ownership, stable inputs and deterministic integration.
The coordinator owns shared integration, Git, build/native slots and acceptance.
Workers do not stage, commit, push, switch branches, or overlap heavy checks.

## Verification and completion

Run the narrowest useful checks for changed behavior and affected invariants;
prefer targeted Nextest/scoped Cargo. Full suites, release builds and native
campaigns are not automatic: require an explicit gate or concrete technical
reason, and honor user verification budgets and shared slots. Diagnose failures
at their responsible boundary; never hide a failure by deleting or weakening
tests.
Report deferred evidence as pending.

Native/visual claims require actual evidence. Distinguish implemented, static,
automated, runtime, visual and accepted states. For GPUI stable executable and
fixture policy, use [stable Windows test applications](docs/plans/gpui-ui-parity/EXECUTION_DIRECTIVE.md#stable-windows-test-applications).
Before completion inspect the diff/status, intended integration, tests,
compatibility and remaining risks. Report changes, decisions, files, tests,
actual commands/results and open checks; do not start another milestone.

## Git rules

Preserve branch, user changes and remote configuration. Never rewrite history,
force-push or perform destructive operations. The coordinator alone mutates
Git. Keep commits scoped and coherent; use informative Conventional Commit
subjects and planned stage tags (`<type>(<scope>): [M#-X] <description>`).
Commit before materially different work, not for trivial/WIP changes. Before a
commit verify branch, HEAD, upstream, staged paths and no unresolved merge.

### Best-effort push after commits

On coordinator start/resume inspect `git remote -v`,
`git remote get-url --push --all origin`, and `git branch -vv`. Use `origin`
for GitLab fetch/pull. Immediately after each successful local commit, attempt
one non-force push of only the current branch with explicit refspec to the
verified GitLab URL. If `origin` has multiple push URLs, push to the verified
GitLab URL directly. Verify with
`git ls-remote --exit-code <url> refs/heads/<branch>` and compare the SHA to the
commit (or verify an advanced tip contains it). Never change remotes, push
another branch, or retry in a loop. On failure/unavailability preserve local
work and report it; push is not a prerequisite for continuing.

## Testing and documentation

Test changed behavior, not unrelated systems. For app test profiles unset Paste
Sequences Next/Cancel shortcuts before construction; preserve production
defaults and use disposable data. Never casually use production data or
clipboard contents. Keep one authoritative record per fact; update docs for
material behavior/workflow changes without creating duplicate status/plans.
For GPUI records see [DOCUMENTATION_PROTOCOL](docs/plans/gpui-ui-parity/DOCUMENTATION_PROTOCOL.md).

## Autonomous decisions and blockers

Choose ordinary implementation details from current architecture, patterns,
tests and compatibility. Ask only for genuinely non-inferable product or
destructive choices, or conflicting requirements. For persistent blockers
preserve partial work/evidence, stop identical retries, distinguish causes
from hypotheses and report the smallest safe next step/authority. Continue
independent work when safe; never claim unfinished acceptance is complete.

## Agent orchestration and routing

Use configured roles when they materially help. Keep one owner through related
fixes; reuse findings, delegate bounded work and review substantial/risky
changes. Avoid duplicate discovery, needless concurrency and polling. GPUI role
routing is in [balanced agent allocation](docs/plans/gpui-ui-parity/EXECUTION_STRATEGY.md#balanced-agent-allocation);
client configurations are separate and runtime selection must be checked.

### Codex model and allowance defaults

For Codex, use these defaults over older model/concurrency recommendations in
linked execution documents; preserve their goal, scope and acceptance requirements.
Runtime selection must be verified; preserve permissions and supported config keys.

| Role | Model / effort |
| --- | --- |
| Root orchestrator | Sol 6.2 Low |
| Unnamed subagent, explorer, bulk_implementer | Luna High |
| implementer, planner, routine_reviewer | Luna Max |
| complex_implementer | Astra 6.3 Medium |
| escalation_implementer | Astra 6.3 High |
| reviewer (architectural) | Sol 6.2 Low |
| verification_worker, documentation_worker | Luna High |

Use default service tier, High in explicit Plan mode and at most four concurrent
subagents. Route structural/high-risk work directly to complex_implementer;
reserve escalation for evidence-backed blockers, not repeated identical retries.

### Allowance-efficient orchestration

Optimize accepted, verified work per weekly allowance; speed is secondary.
Root owns scheduling, dependency/file ownership, integration, acceptance, Git,
shared verification slots and exceptional decisions. Delegate routine discovery,
implementation, diagnostics, tests, documentation and review; do not repeat
worker investigations unless evidence is missing or risk warrants it.
Reuse approved handoffs; batch related changes with disjoint ownership. Prefer
blocking waits when supported; never repeatedly poll unchanged worker status.
Retire completed workers; reuse a worker for related fixes only while useful.
Use concise handoffs and results, avoid rereading unchanged documents and large
logs, and evaluate compaction or checkpoint renewal around 100k–150k active
context tokens when supported; balance against cache loss. Do not restart mid-work.
Use deterministic scripts for build monitoring, exit codes and log summaries;
inspect relevant failures, not continuous output. Keep one heavy Cargo process
and one native desktop controller; never skip required acceptance gates.
Use routine_reviewer for low-risk coherent batches and reviewer for architecture,
shared state, Windows lifecycle, input authority or other high-risk changes.
Do not require both reviews unless risk or findings justify it. Delegate native
validation only to a worker with actual tool access and an exclusive desktop slot.
Track accepted milestones per observed weekly allowance delta, first-pass acceptance,
rework, escalation, root activity and cached/uncached tokens when available in
existing checkpoints. Aim for 15–25% root usage events as a diagnostic, not a quota;
usage events and raw tokens are not billing shares. Do not invent missing metrics.

### Planner agent

Inspect only enough source/tests to identify owner, callers, dependencies,
invariants and test seams. Produce actionable handoffs; do not implement, run
routine builds, speculate or prescribe ordinary helper details.

### Implementation agent

Follow exactly one handoff, inspect relevant source/tests, implement the
smallest complete change, use the coordinator's verification slot, and report
actual results and remaining risks. Escalate genuine blockers with evidence.

### Review agent

Review assigned diff and relevant context against goal/handoff. Report concrete
correctness, ownership, compatibility, integration, test or acceptance findings.
Do not edit, run unscheduled tests, or turn style preferences into findings.

## Documentation and comments

Prefer clear types/names/control flow. Comment rationale, platform constraints,
invariants and non-obvious safety only. Update user-facing docs when behavior
materially changes.

## Codex Stalled-Goal Markdown Reports

For a substantial Goal, Kickstart, integration phase or queue that genuinely
stops Blocked, Deferred, Paused or after exhausted acceptance, create one
concise tracked report when safe. Queue path:
`docs/plans/execution/<queue-id>/stalls/GXX-checkpoint-UTC-timestamp.md`
or `INTEGRATION-phase-UTC-timestamp.md`, indexed from that queue's
`INTEGRATION_STATUS.md`. Standalone path:
`docs/plans/execution/standalone/goal-slug/stalls/UTC-timestamp.md` on its task
branch; standalone Goals do not need a queue branch.

Record Goal/checkpoint, time/state, worktree/branch and preparation-time
local/upstream/base/carry/accepted SHAs; verified behavior and missing gates;
exact failed/unrun command/scenario, expected/actual, diagnosis, exit/time and
deadline/cleanup/output-drain evidence when known; attempts and remaining
authorization/correction budget; dependencies and proven causes versus
hypotheses; staged/unstaged/untracked/merge state; preserved partial-work
location and confirmation it was not discarded; and smallest safe next action,
authority and consequences. Timestamp uncommitted/unpushed claims. Do not
include secrets/private payloads or claim GitHub visibility without verified
push. Keep the external queue ledger/raw receipts authoritative; update its
compact index and reference restricted evidence safely.

For a report commit, stage only `AGENTS.md` if changing this policy, the
applicable index and that stop's report. Verify branch/HEAD/upstream/staged
paths and no unsafe merge before committing; a reporting commit is not an
accepted implementation checkpoint. Use `docs(queue): record blocked
<goal>/<checkpoint>` for queue reports. Push once normally, never force/rewrite
or retry. If tracked reporting is unsafe, preserve it in the existing external
ledger until safe reconciliation.
