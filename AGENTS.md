# AGENTS.md

Repository-wide engineering rules. Current task and checked-out source define
scope and behavior. For GPUI parity, [functionality-first policy](docs/FUNCTIONALITY_FIRST_POLICY.md)
governs migration operations. [Kickstart](docs/CODEX_KICKSTART_GPUI_UI_PARITY.md)
and its A–D packets define the approved execution scope.

## Authority and source of truth

Follow the current request and assigned handoff: objective, ownership,
invariants, exclusions, dependencies, tests and done criteria. Inspect relevant
source, callers, types, tests and existing changes first; reconcile actual
repository state, not historical assumptions. Report material conflicts.

For GPUI, [STATUS.md](docs/plans/gpui-ui-parity/STATUS.md) is the single current
continuation record across Codex and OpenCode. Resume from it, reconciled with
the checkout. Follow the Kickstart startup procedure and preserve the complete
[master goal](docs/CODEX_GOAL_GPUI_UI_PARITY.md).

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
fixture policy, use [Pass C](docs/PASS_C_NATIVE_INTEGRATION.md).
Before completion inspect the diff/status, intended integration, tests,
compatibility and remaining risks. Report changes, decisions, files, tests,
actual commands/results and open checks. For GPUI, continue independent
approved packages after checkpoints until the delivery gate or a genuine blocker.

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
For GPUI records follow the [functionality-first policy](docs/FUNCTIONALITY_FIRST_POLICY.md).

## Autonomous decisions and blockers

Choose ordinary implementation details from current architecture, patterns,
tests and compatibility. Ask only for genuinely non-inferable product or
destructive choices, or conflicting requirements. For persistent blockers
preserve partial work/evidence, stop identical retries, distinguish causes
from hypotheses and report the smallest safe next step/authority. Continue
independent work when safe; never claim unfinished acceptance is complete.

## Agent orchestration and escalation

Maximize accepted, verified work per weekly allowance. For GPUI, optimize
accepted functionality per elapsed hour and allowance, preserving correctness.
The coordinator may dynamically dispatch as many useful subagents as the
effective runtime allows. There is no additional project cap. Aggressively
parallelize independent GUI comparisons, source investigations, implementation,
regression discovery and reviews. Assign separate plugin families to different
agents when useful. Reuse agents where practical and never dispatch just to
fill capacity. Give each concurrent writer exclusive files and serialize edits
to overlapping paths and shared contracts. The coordinator alone integrates,
commits and pushes. Keep at most one heavy Cargo invocation and one native
Windows desktop controller active at a time. Follow the
[batching policy](docs/FUNCTIONALITY_FIRST_POLICY.md#4-concurrency-and-throughput)
across screens before committing to a costly build.
Continue independent implementation across package boundaries until a genuine
verification dependency or acceptance gate requires a build. Collect accessible
native findings across screens before ordinary corrections and consolidated replay.
For Codex, the active profile in `.codex/config.toml` and
`.codex/agents/*.toml` governs model assignments, reasoning effort, service
tier and concurrency. Select roles by responsibility and risk. Use their
configured settings even when multiple roles share a model or effort level.
Never derive overrides from role descriptions, historical tables or receipts.
Verify runtime support and preserve permissions, engineering and acceptance
requirements.

- Coordinator owns scheduling, dependencies, integration, acceptance, Git and
  shared verification slots. Delegate substantial work; handle trivial operations
  directly when delegation costs more.
- Use `explorer` for discovery, `planner` for bounded handoffs,
  `bulk_implementer` for established patterns and `implementer` for nontrivial
  routine changes. Delegate diagnostics/tests to `verification_worker` and
  checkpoint documentation to `documentation_worker`.
- Use `routine_reviewer` for ordinary batches and `reviewer` for shared architecture,
  state, Windows lifecycle, input authority or elevated risk. Review relevant diffs
  and evidence without editing or running unscheduled tests. Avoid duplicate reviews.
- Select the lowest capable role, including for lengthy or cross-component work
  with clear ownership, invariants and acceptance criteria. Before escalating,
  distinguish insufficient capability from missing context, unclear requirements,
  incorrect assumptions, environmental limits and incomplete diagnostics.
- Prefer a bounded correction by the current worker when new evidence supports it.
  Route genuinely complex work to `complex_implementer`; use `escalation_implementer`
  for an alternative specialist and `advanced_implementer` for evidence-backed
  difficult blockers. Use `final_escalation_implementer` only for a distinct,
  justified independent approach. Escalation does not authorize a settings override.
- Escalation requests are advisory; the coordinator selects the lowest capable role.
  Carry forward diffs, diagnostics, failed approaches and a concrete new hypothesis.
  Task length, elapsed time, file count and implementation volume alone do not
  justify escalation. Do not require every tier to fail first or repeat failed
  approaches without new evidence. Missing tool access requires a capable runtime.
- Never exceed configured model or reasoning ceilings without explicit user
  authorization. When escalation is unjustified or exhausted, preserve partial
  work and evidence, record the blocker and continue independent work.
- Batch disjoint work within the effective runtime limit. Reuse useful worker
  context, retire completed workers, prefer blocking waits and avoid repeated polling,
  duplicate investigation, large logs and rereading unchanged documents.
- Evaluate compaction or checkpoint renewal around 100k–150k active context tokens;
  balance against cache loss and never restart mid-work.
- Use deterministic build monitoring and concise diagnostics. Maintain one heavy
  Cargo process and one native desktop controller; native workers require actual
  tool access. Preserve all mandatory acceptance gates.
- Track accepted milestones per observed weekly allowance delta, first-pass
  acceptance, rework, escalation and agent/token activity in existing records when
  available. Aim for 15–25% root usage events as a diagnostic, not a quota or billing
  share. Never invent telemetry.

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
