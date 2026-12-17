# Resume Existing GPUI Goal — Full Agent Restart and Usage-Efficiency-First Strategy

The restart configuration and resume point below are historical. Use the checked-in [project configuration](../.codex/config.toml), [agent definitions](../.codex/agents), [execution strategy](plans/gpui-ui-parity/EXECUTION_STRATEGY.md), and [current resume point](plans/gpui-ui-parity/PROGRESS.md#current-resume-point). Follow the [mandatory startup sequence](CODEX_KICKSTART_GPUI_UI_PARITY.md#mandatory-startup-and-resumption). The goal and its acceptance criteria carry forward.

GitLab `origin` is the active remote. Check `git remote -v`, `git remote get-url --push --all origin` and `git branch -vv` before continuing. Leave `github` inactive. Immediately after every successful commit, the orchestrator pushes only the current development branch to the configured GitLab URL and verifies the remote contains the committed SHA. Use the [current repository Git workflow](../AGENTS.md#best-effort-push-after-commits).

## Primary instruction

Resume the existing Multi Launcher GPUI migration on `feat/gpui-ui-parity` from its latest coherent implementation checkpoint.

Treat this as a **full effective restart of the agent execution environment, configuration, orchestration, and delegation strategy**, but not a restart of the development goal.

I am changing the orchestrator model and updating the project-level `.codex/config.toml` and `.codex/agents/` definitions to improve implementation throughput, token efficiency, subscription allowance utilization, and development reliability.

Preserve all established product requirements, user priorities, architectural decisions, completed implementations, validation evidence, and remaining acceptance obligations.

The immediate development objective remains delivering a genuinely daily-driveable GPUI version of Multi Launcher with sufficient ordinary-use parity with egui, including the floating-window and native Dock/Undock behavior I have previously established.

Do not treat the agent configuration transition as completion of the assigned task. Resume implementation autonomously after establishing the new execution environment.

---

# 1. Perform a complete agent configuration restart

Do not carry forward the previous orchestrator's model assignments, reasoning preferences, concurrency assumptions, agent identities, or delegation decisions without verifying them against the current configuration.

Read and reconcile:

- `.codex/config.toml`
- Every applicable `.codex/agents/*.toml` definition.
- Root `AGENTS.md`.
- Applicable nested agent instructions.
- User-level configuration affecting the project.
- Active client, session, command-line, environment, and managed configuration overrides where relevant.

Verify the installed Codex version and the effective configuration supported by that version.

Confirm that:

- The current orchestrator is actually running with the intended model and reasoning effort.
- The project configuration is trusted and loaded.
- Custom agent definitions are recognized.
- Model identifiers and reasoning levels are supported.
- Default subagent settings are correct.
- Named custom agents receive their intended overrides.
- The requested concurrency limit is effective.
- The service tier is correct.
- Existing permissions, sandbox restrictions, and approved command policies remain intact.

Do not assume that rereading a configuration file changes the current orchestrator's effective model.

If this session has retained outdated root settings, use the supported configuration mechanism to reconcile them where possible. If an actual client or fresh-thread restart is required, identify that precisely instead of falsely claiming that the configuration has been reloaded.

Do not silently substitute unavailable models or unsupported reasoning levels.

Retire any obsolete subagents associated with the previous execution strategy. Confirm their completed handoffs and ensure that no old source writer, Cargo process, or desktop controller still owns an active operation before beginning new work.

Spawn fresh agents using the newly verified definitions.

---

# 2. Recover the existing GPUI development goal

Inspect the current branch, HEAD, upstream, working tree, recent commits, staged and unstaged changes, and existing continuation records.

Remain on:

`feat/gpui-ui-parity`

Do not create a new branch, auxiliary worktree, or separate implementation initiative.

The latest known reference at the time of this instruction is:

- Handoff commit: `cd4bf922662bd3508a4e1165e7453348a2997567`
- Last implementation commit: `a797b7e79b9874516b3382d825b6df949d32affc`
- Latest completed implementation: Attached floating Mouse Gestures manager.
- Latest documented next action: P0.18 checked native Mouse Gestures manager, increment A.

These are reference points, not authorization to reset newer local work. Reconcile them against the actual current checkout and honor any subsequent valid implementation progress.

Follow the mandatory startup and resumption sequence in:

`docs/CODEX_KICKSTART_GPUI_UI_PARITY.md`

Read the governing documents:

- `docs/CODEX_GOAL_GPUI_UI_PARITY.md`
- `docs/CODEX_KICKSTART_GPUI_UI_PARITY.md`
- `docs/plans/gpui-ui-parity/USER_PRIORITIES.md`
- `docs/plans/gpui-ui-parity/DAILY_DRIVER_WINDOWING.md`
- `docs/plans/gpui-ui-parity/EXECUTION_STRATEGY.md`
- `docs/plans/gpui-ui-parity/PLUGIN_MATURITY_REGISTER.md`
- `docs/plans/gpui-ui-parity/DAILY_DRIVER_READINESS.md`
- `docs/plans/gpui-ui-parity/PROGRESS.md`
- `docs/plans/gpui-ui-parity/CHECKPOINTS.md`
- `docs/plans/gpui-ui-parity/GOAL_REGISTER.md`
- `docs/plans/gpui-ui-parity/PARITY_MATRIX.md`
- `docs/plans/gpui-ui-parity/VALIDATION_STRATEGY.md`
- `docs/plans/gpui-ui-parity/VALIDATION_LOG.md`
- `docs/plans/gpui-ui-parity/KNOWN_ISSUES.md`
- `docs/plans/gpui-ui-parity/BLOCKERS.md`

Also inspect the relevant execution tracking and pause records under:

`docs/plans/execution/standalone/gpui-ui-parity/`

Read the current authoritative contracts completely. For large historical ledgers, retrieve the relevant current checkpoint, evidence, dependencies, and unresolved issues without repeatedly loading unrelated historical entries.

Distinguish historical instructions and completed work from active requirements.

Do not:

- Restart completed milestones.
- Discard existing implementation progress.
- Reset to an older checkpoint.
- Repeat unaffected verification.
- Recreate the existing planning system.
- Infer acceptance merely because a feature exists or compiles.

Use current source and applicable committed evidence as the implementation authority.

---

# 3. Preserve my current product objectives

## 3.1 Immediate objective: Daily-Driver Readiness

The immediate priority is Pass A, bringing the established P0 workflows to sufficient daily-driver parity with egui.

Use `USER_PRIORITIES.md` as the authoritative ordering and `DAILY_DRIVER_READINESS.md` as the readiness ledger.

The established 19 P0 workflow families include:

1. Main launcher and general Search.
2. Saved and indexed applications, execution, and authoring.
3. Folder search, opening, management, and aliases.
4. Bookmark search, opening, management, and aliases.
5. Windows Explorer drag-and-drop.
6. Omni Search.
7. Clipboard Modify.
8. Clipboard Snippets.
9. Notes, Quick Notes, and essential Markdown editing.
10. MultiManager.
11. Calculation Pad.
12. Keyboard and physical numpad navigation.
13. Global hotkeys, launcher visibility, focus, and virtual desktops.
14. Essential Settings, application authoring, and plugin configuration.
15. Google Search and ordinary web providers.
16. Temporary Files.
17. Timers and Alarms.
18. Ordinary Mouse Gestures.
19. Common Jump Mode.

Preserve the existing ordering and any recorded dependency-driven resequencing.

The target is Stage 3 or higher for each essential workflow, not exhaustive Stage 4/5 refinement before the ordinary daily-driver set becomes usable.

At the latest recorded pause:

- All 19 P0 workflow families have real minimum-functional implementations.
- Sixteen remain at Stage 2.
- Three are recorded at Stage 3 or higher.
- The separate window/workspace acceptance requirement remains open.
- Live Windows desktop verification remains paused.

Reconcile these counts against newer evidence rather than treating them as immutable.

## 3.2 Floating-window and native hosting requirements

The persisted contract in:

`docs/plans/gpui-ui-parity/DAILY_DRIVER_WINDOWING.md`

is mandatory.

This is a fundamental usability requirement, not optional visual refinement.

The GPUI application must reproduce the familiar egui workspace model:

- Attached tools appear as independently movable and resizable internal windows where egui supports that behavior.
- Multiple different tools remain open concurrently.
- Independent instances remain supported where the egui baseline permits them, especially different Note Editors.
- Attached windows have independent focus, stacking, geometry, content scrolling, and lifecycle.
- Reopening an existing tool raises or reuses the appropriate session.
- Supported tools can Undock or Pop Out into separate native Windows windows.
- Dock returns the same session to its internal floating presentation.
- Native host transitions preserve applicable editing state, document identity, undo/redo, selection, caret, scroll, drafts, and ongoing work.
- Pending operations and incompatible editing states must be handled safely.
- Close, Escape, cancellation, and dirty document decisions remain scoped to their correct owners.

Do not regress the application back toward full-width inline plugin panels underneath Search.

Reuse the established floating workspace, retained utility hosting, checked editor transfer, and native activation infrastructure.

Hash, Notes, Calculation Pad, Clipboard Modify, Clipboard Snippets, Quick Notes, Settings, Timer/Alarm, MultiManager, and the already migrated authoring surfaces provide concrete implementation precedents.

Do not repeat foundational discovery or redesign these mechanisms without evidence of a genuine architectural defect.

Preserve the existing narrow `gpui-base` patch and its provenance. Reuse its supported transfer mechanisms where applicable. Expand the patch only when a concrete requirement cannot reasonably be satisfied using existing APIs.

## 3.3 Launcher appearance and interaction

Keep the GPUI version visually recognizable and functionally familiar to the egui version.

Preserve:

- Stable top-centered Search.
- Dashboard when Search is empty and the relevant preference is enabled.
- Search results when the query is nonempty.
- Independent tool sessions across Search and Dashboard transitions.
- Familiar title bars, control organization, information density, typography, theme behavior, and sensible default window sizes.
- Keyboard and numpad workflows.
- Correct global invocation and virtual-desktop restoration.

Complete ordinary attached-size and geometry persistence where the egui baseline requires it.

Detailed cosmetic refinements may remain deferred when they do not materially affect ordinary use.

## 3.4 Dashboard and subsequent priorities

After the primary daily-driver work, prioritize:

- Dashboard and Dashboard Editor.
- Frequently useful Dashboard widgets.
- File Search and Preview.
- The remaining established P1 functionality.

Address the basic launcher home presentation and necessary Dashboard hosting dependencies alongside current workspace work.

Do not require all 39 Dashboard widgets to be implemented before ordinary daily use becomes practical. Prioritize useful widgets according to the existing user priorities.

Retain the established lower priority of Clipboard History, Radial Menu, Table Utility, CSV Viewer, and other less frequently used features.

Do not remove them from the full migration scope.

## 3.5 Preserve the complete original goal

The intermediate daily-driver milestone does not replace the original G00–G26 parity program.

Keep:

- The complete egui frontend and recovery option.
- Both frontend selections within the ordinary executable.
- One authoritative shared application engine.
- Canonical configuration and data compatibility.
- Renderer-independent feature behavior.
- Original functional, native, accessibility, performance, lifecycle, and regression requirements.

Continue the remaining migration after the daily-driver milestone is satisfied.

---

# 4. Adopt the usage-efficiency-first agent configuration

Validate and adopt the following intended allocation.

| Agent | Model identifier | Default reasoning effort |
|---|---|---|
| Orchestrator | `gpt-6.2-sol` | `low` |
| Planner (`planner`) | `gpt-6.2-sol` | `low` |
| Primary Implementer (`implementer`) | `gpt-6-luna` | `max` |
| Complex Implementer (`complex_implementer`) | `gpt-6.2-sol` | `low` |
| Routine Explorer (`explorer`) | `gpt-6-luna` | `high` |
| Unnamed subagent | `gpt-6.2-sol` | `low` |
| Bulk Implementer (`bulk_implementer`) | `gpt-6-luna` | `high` |
| Escalation Implementer (`escalation_implementer`) | `gpt-6.2-sol` | `medium` |
| Reviewer (`reviewer`) | `gpt-6.2-sol` | `low` |

Configuration targets:

- Maximum concurrent subagent threads per session: 6.
- Maximum simultaneous implementation agents: 3, when work is genuinely independent.
- Maximum simultaneous Cargo builds or heavy verification processes: 1.
- Maximum live Windows desktop controllers: 1.
- Service tier: `default`.
- Preserve existing resource constraints, trusted configuration, and deliberate Plan mode settings unless a change is explicitly required.

Inspect the actual local configuration first.

If these settings are already correctly installed, retain them.

If configuration changes remain incomplete, reconcile or create the required custom role definitions while preserving their useful existing developer instructions.

The committed configuration previously used four concurrent threads, Sol Medium for the parent, planner and reviewer, and Luna Max for the implementer. Treat that as historical context, not the intended current allocation.

Ensure unnamed/default subagents do not unintentionally inherit an obsolete expensive configuration.

Use the configuration keys supported by the installed Codex version. Do not invent unsupported settings or assume that agent instructions enforce sandbox restrictions that belong to the parent session.

---

# 5. Agent routing and escalation

## 5.1 Orchestrator

The orchestrator owns:

- Overall goal continuity and user priorities.
- Batch selection and dependency scheduling.
- Agent allocation and escalation.
- Source ownership.
- Integration and Git coordination.
- Compilation and verification scheduling.
- Checkpoint and readiness tracking.
- Recovery from interruptions.

Use Low reasoning for ordinary coordination.

Escalate the relevant bounded task when architecture, correctness, integration, or repeated failures require more reasoning.

Avoid performing an expensive full architectural investigation for every routine implementation checkpoint.

## 5.2 Planner

Use Sol Low for ordinary planning and established migration patterns.

The planner should identify:

- A coherent implementation objective.
- Existing source ownership and reusable mechanisms.
- Dependencies and appropriate agent selection.
- Exact file and component ownership.
- Independent parallelization opportunities.
- Required invariants and non-goals.
- Narrow verification requirements.
- Objective done criteria.

Escalate to Medium or higher when the next milestone involves substantial architectural ambiguity or a high-risk shared boundary.

Keep planning proportional. Do not perform implementation work in advance.

## 5.3 Primary Implementer

Use Luna Max for nontrivial, well-defined milestones. Route complex cross-component, architectural, shared-infrastructure and high-risk assignments to Sol Low via `complex_implementer`. Begin 60–80% of eligible implementation assignments with Luna where correctness permits. Use Luna High exploration for bounded source questions and reuse approved plans.

Assign:

- Critical-path plugin work.
- Moderately complex feature migrations.
- Integration and behavioral corrections.
- Shared infrastructure adoption where the pattern is established.
- Typed commands, checked operations, and ordinary Rust implementation.

Escalate to Sol Medium or supported High when a difficult blocker or regression warrants it. Avoid repeated weak retries.

## 5.4 Bulk Implementers

Use Luna High for narrowly defined, repeatable, independent implementation work.

Suitable assignments include:

- Established floating-window adoption patterns.
- Well-specified plugin migrations.
- Routine GPUI control transplantation.
- Mechanical and localized refactoring.
- Straightforward regression tests.
- Bounded documentation reconciliation.

Provide exact source scope and acceptance criteria.

Do not assign speculative architecture, sensitive persistence redesign, or shared native lifecycle changes merely to keep additional implementers active.

## 5.5 Escalation Implementer

Use Sol Medium for:

- Complex Rust ownership and lifetime problems.
- Native Windows window activation or foreground ownership.
- Concurrent retained-view and editor-state transitions.
- Clipboard access and race conditions.
- Canonical persistence and data-integrity issues.
- Global hotkey or virtual-desktop behavior.
- Repeated implementation or integration failures.
- Difficult compiler or test regressions.

Use stronger reasoning for an exceptionally difficult bounded task when justified and supported.

Prefer early escalation over multiple unsuccessful low-effort attempts.

## 5.6 Reviewer

Use Sol Low for routine diff-based reviews of coherent implementation batches.

Prioritize:

- Correctness and behavior.
- egui parity.
- Real implementation versus placeholders.
- Ownership and lifecycle.
- Data integrity.
- Regressions and meaningful tests.
- Actual acceptance evidence.

Escalate review effort for high-risk native integration, unsafe Rust, persistence, concurrency, shared architecture, or difficult regressions.

Do not make every checkpoint undergo an exhaustive repository-wide review.

---

# 6. Parallel execution and source ownership

Use six concurrent subagent threads as available capacity, not a requirement to occupy every thread.

When suitable independent work exists, prefer:

- One Primary Implementer.
- Up to two Bulk Implementers.
- A Planner and Reviewer at appropriate checkpoints.

However, the existing GPUI migration uses a single checkout and historically requires one active source writer.

This directive authorizes limited parallel implementation only when the Planner and Orchestrator establish genuinely independent work packages with disjoint source and component ownership.

## Parallel writing is permitted only when:

- Exact file ownership is assigned before work begins.
- No shared source file needs concurrent modification.
- Neither implementation depends on uncommitted changes from another.
- No competing changes affect the same domain owner, persistence contract, host lifecycle, or runtime state.
- Integration can be performed deterministically.
- Verification can be scheduled against a stable source snapshot.

Do not permit competing writers to common files such as `src/gpui_frontend.rs`, shared floating-workspace infrastructure, shared utility hosting, common application state, Cargo configuration, or canonical planning ledgers.

When multiple plugin migrations require common root integration:

- Establish the common contract first.
- Delegate independent feature-module work where practical.
- Serialize shared root integration through one designated writer.
- Centralize compilation, review, and checkpoint publication.

Use one active source writer for overlapping, dependent, high-risk, or architecture-sensitive work.

If independence cannot be established, use parallel read-only planning, investigation, test preparation, and review instead.

Do not introduce worktrees, auxiliary clones, or per-agent branches solely to increase concurrency.

Only the orchestrator coordinates Git commits, integration, canonical tracking-document updates, and push attempts.

---

# 7. Agent lifecycle and token efficiency

Optimize for useful accepted work rather than the amount of agent activity.

- Assign bounded work packages with explicit completion criteria.
- Retire agents after completing their assignments and collecting their handoffs.
- Spawn fresh agents for materially different tasks.
- Avoid maintaining indefinite Planner or Reviewer threads.
- Avoid excessive polling and status requests.
- Prefer completion notifications where supported.
- Pass concise handoffs containing relevant paths, established architecture, requirements, and open evidence.
- Reuse established decisions and working implementation patterns.
- Avoid repeatedly loading entire historical checkpoint and validation ledgers.
- Redirect extensive compiler and test output to local logs.
- Inspect relevant diagnostic excerpts rather than flooding agent context with complete logs.
- Avoid redundant investigations between the planner, implementer, reviewer, and orchestrator.
- Do not perform repeated independent reviews merely because more agents are available.

Do not sacrifice required correctness evidence or authoritative product requirements to reduce context usage.

---

# 8. Preserve compilation-aware development

Continue the established breadth-first, compilation-aware strategy.

The current repository's recent frontend-only focused verification builds have frequently completed in approximately 25–50 seconds, whereas shared-library changes have sometimes required 10–30 minutes.

Use actual current measurements rather than assuming either duration applies universally.

Preserve:

- Existing locked `fast-dev` development checks.
- Focused Nextest verification.
- Compiler and linker resource constraints.
- Stable build profiles, flags, toolchain, target directory, and caches.
- One heavy Cargo process at a time.

Group related changes at shared compilation boundaries.

Prefer frontend-local changes where the existing architectural ownership permits them. Do not move domain behavior into the frontend solely to reduce build time.

Use inexpensive scoped Cargo checks during development.

Batch compatible linked verification across coherent implementation work when safe.

While a long build runs, use available agents for bounded read-only investigation, next-batch planning, review of stable committed changes, and fixture preparation.

Do not mutate the inputs of an active build.

Do not:

- Run a complete Nextest suite after every GUI.
- Rebuild unrelated targets unnecessarily.
- Repeatedly invalidate compilation caches.
- Run multiple Cargo builds concurrently.
- Run Rust builds solely to validate Markdown or TOML changes.
- Undertake speculative workspace or crate restructuring without concrete measured benefit.

Preserve the existing native test-profile rules, including disabling the Paste Sequence Next and Cancel shortcuts before constructing owned test applications without changing production defaults.

---

# 9. Resume the exact current implementation checkpoint

The latest committed pause record identifies:

**P0.18 — Checked native Mouse Gestures manager, increment A.**

Unless newer committed or valid local progress supersedes it, resume this work after completing the agent configuration restart.

## Increment A

Inspect the relevant owners:

- `src/gpui_frontend/gesture_editor.rs`
- `src/gpui_frontend/utility_host.rs`
- `src/gpui_frontend/utility_mount.rs`
- `src/gpui_frontend/timer_host.rs`

Use the existing Timer hosting implementation as a concrete precedent.

Implement exact host and operation receipts. Separate checked database and Settings/runtime-apply settlement from optional native window delivery so issued work can settle against the same retained editor if its native HWND is lost.

Preserve:

- The existing `GpuiGestureOwner`.
- Runtime capture and release behavior.
- Row-enable blur and activation leases.
- Busy and dirty decisions.
- Rename behavior.
- Restart safeguards.

Keep the native route unavailable until its transfer mechanism is correctly wired.

Use the bounded locked launcher check and focused review described in the committed handoff.

## Increment B

Implement the checked native host transition using the existing infrastructure.

Prepare and validate the seven destination Kit controls, preserving applicable histories, selections, picker state, scroll, drafts, and exact focus.

Use the stock `mouse-gestures` remembered presentation and geometry settings.

Require exact native window authority and positive Dock acknowledgement.

Recover an unexpectedly lost native host into the same retained attached editor after issued work settles.

Keep Bind action, recorder canvas, and Mouse Gesture Settings as separate dependent implementation slices.

Use grouped focused Nextest verification after integration.

Then proceed through the remaining applicable daily-driver hosting and functional gaps according to the governing priorities.

Do not restart the already completed floating Mouse Gestures attachment.

---

# 10. Restore native Windows verification

The earlier pause for agent configuration and the longer-standing pause in live desktop verification are separate matters.

Resuming agent execution does not establish that native desktop access has recovered.

At the next appropriate coherent checkpoint, investigate the current desktop verification capability.

Do not assume that an earlier desktop-control interruption remains an active environmental blocker indefinitely.

Attempt a small controlled native smoke test using an owned test profile and the previously successful desktop interaction methodology.

Establish whether the environment can:

- Launch the actual GPUI application.
- Inspect its window.
- Enter Search text.
- Open a utility.
- Interact with its floating frame.
- Capture its appearance.
- Close the application cleanly.

If successful, resume grouped native Windows verification.

If unsuccessful, record the exact observed failure, attempted recovery, remaining capability or permission requirement, and whether user intervention is necessary.

Do not enter an indefinite retry loop.

Continue safe independent implementation while genuine environmental limitations remain, but do not claim Stage 3 readiness or native acceptance based on headless tests.

Prioritize the essential Windows scenarios:

- Global hotkey invocation with appropriate physical or known-duration evidence.
- Virtual-desktop restoration.
- Physical numpad navigation.
- Concurrent floating-window movement, resizing, collapse, focus, and stacking.
- Dirty editor Dock/Pop Out and editing-state preservation.
- Clipboard Modify and Snippets with the actual Windows clipboard.
- MultiManager capture, reconnect, and placement.
- Explorer drops and native authoring.
- Temporary Files, Timers, Mouse Gestures, and remaining Settings workflows.
- Dashboard/Search transitions.
- Applicable geometry persistence.

Use the established matched 1516 × 937 physical-pixel comparison at equivalent scaling and application state.

Produce coherent candidate builds and verify related scenarios together rather than compiling after every minor correction.

Retain earlier native evidence for its demonstrated scope and revalidate affected behavior only where subsequent changes require it.

---

# 11. Persist the revised execution strategy

The usage-efficiency-first strategy must survive future sessions, model changes, compaction, and agent restarts.

Inspect and reconcile the current instructions in:

- `AGENTS.md`
- `.codex/config.toml`
- `.codex/agents/*.toml`
- `docs/CODEX_GOAL_GPUI_UI_PARITY.md`
- `docs/CODEX_KICKSTART_GPUI_UI_PARITY.md`
- `docs/plans/gpui-ui-parity/EXECUTION_STRATEGY.md`
- `docs/plans/gpui-ui-parity/DAILY_DRIVER_WINDOWING.md`
- Applicable planning and tracking documents.

Persist the complete usage-efficiency-first execution policy in:

`docs/plans/gpui-ui-parity/EXECUTION_STRATEGY.md`

Use concise links and consistent references from other governing documents.

Reconcile outdated model assignments, reasoning levels, thread limits, and delegation instructions.

Specifically reconcile the historical one-active-source-writer requirements with the new conditional parallel-write authorization.

Preserve one writer for overlapping and architecture-sensitive work. Allow parallel implementation only under the independent ownership constraints defined in this directive.

Do not weaken:

- Product scope.
- Daily-driver requirements.
- Native verification requirements.
- Data integrity safeguards.
- Shared-engine ownership.
- Branch discipline.
- Existing approval and security policies.
- Original full-parity acceptance.

Preserve the detailed user windowing contract. Modify only its execution-coordination wording where necessary to remain consistent with the new policy.

Ensure the mandatory startup and resumption process requires reading the current agent configuration and authoritative strategy after every relevant restart or role change.

Use the existing documentation protocol. Do not create another competing execution ledger.

Commit configuration and documentation reconciliation separately.

Do not claim product implementation progress merely because agent configuration or planning documents were updated.

---

# 12. Optimize accepted progress and allowance consumption

Optimize the remaining development goal for:

1. Accepted milestones and verified capabilities per percentage point of weekly Codex allowance.
2. Functional correctness and implementation reliability within the original acceptance scope.
3. Minimal duplicated planning, review, exploration, coordination, and context processing.
4. Compilation-aware verification. Track elapsed time as diagnostic context.

Measure practical outcomes where the information is available:

- Implemented and verified checkpoints.
- Agent model and reasoning allocation.
- Elapsed implementation and verification time.
- Corrective work and failed attempts.
- Compilation and linking cost.
- Agent escalation frequency.
- Available token and allowance usage receipts.

Do not invent precise subscription consumption figures when the runtime does not expose them.

Avoid constructing an elaborate measurement subsystem merely to track agent performance. Use concise checkpoint-level observations and existing usage information.

Evaluate the new configuration based on completed, correct work—not agent count, lines written, commits produced, or nominal model cost alone.

If a lower-effort role consistently causes expensive rework, escalate or recommend a targeted adjustment based on observed results.

Do not silently change the user's intended model allocation or permanent configuration.

---

# 13. Continue autonomous execution

After configuration validation, goal recovery, and documentation reconciliation:

1. Confirm the current branch and exact resumed checkpoint.
2. Record the effective agent configuration.
3. Establish the next bounded implementation batch.
4. Assign appropriate fresh agents.
5. Implement, integrate, verify, review, and commit coherent increments.
6. Continue through the established daily-driver priorities.
7. Resume native verification when available.
8. Deliver a genuinely usable GPUI daily-driver candidate.
9. Continue the remaining original parity program.

Do not terminate execution merely because the agent restart was successful.

Do not ask for routine approval before each milestone.

Do not indefinitely defer the daily-driver candidate while adding lower-priority functionality.

**The immediate success criterion is a sufficiently functional and verified GPUI daily driver that preserves the established egui workspace interaction, floating windows, applicable native Dock/Undock, ordinary plugin functionality, and Windows behavior.**

The final success criterion remains completion of the original GPUI parity goal.

Preserve the existing goal and branch. Continue autonomously until the applicable completion criteria are satisfied or a genuine documented blocker prevents further independent progress.
