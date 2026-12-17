# Multi_Launcher — Resume Active GPUI Parity Goal

## 1. Mission

Resume the currently active Multi_Launcher development goal from the latest committed repository checkpoint.

The overarching objective remains achieving full functional and behavioral equivalence between the GPUI and EGUI implementations of Multi_Launcher, with GPUI becoming a reliable, daily-drivable alternative to EGUI.

Optimize for:

- Maximum accepted implementation work per unit of model usage.
- Functional completeness over unnecessary architectural refinement.
- Rapid, sustainable progress toward EGUI equivalence.
- Minimal user intervention.
- Efficient delegation to appropriately priced specialist models.
- Preservation of existing functionality and established architectural decisions.

This is a continuation of the existing goal, not a new development goal.

## 2. Startup and context recovery

Before beginning implementation:

1. Read `AGENTS.md` and applicable repository instructions.
2. Read the configured OpenCode agent definitions and orchestration policies.
3. Identify the active development branch and latest committed checkpoint.
4. Inspect the working tree for existing uncommitted changes.
5. Locate and read the active `CODEX_GOAL*.md`, `CODEX_KICKSTART*.md`, and relevant progress, checkpoint, and validation documents.
6. Identify completed, partially completed, and outstanding milestones.
7. Recover existing approved plans, architectural decisions, acceptance criteria, and known blockers.
8. Determine which verification and desktop interaction capabilities are actually available in the current OpenCode environment.

The repository and its latest committed state are the source of truth.

Do not recreate existing plans, repeat completed work, reset the active goal, or create redundant tracking documents.

Preserve the current branch unless the existing goal explicitly requires otherwise.

## 3. Priority Zero — GPUI launcher activation and keyboard focus

Before resuming the normal milestone sequence, investigate and resolve the following usability issue.

### Problem

When the GPUI launcher is displayed or restored, it does not consistently acquire foreground window activation and keyboard input focus.

The user should never need to manually click the launcher or its query input field before beginning to type.

### Required behavior

Whenever the user activates, opens, or restores the main GPUI launcher through its normal activation mechanisms:

- The launcher becomes visible.
- The launcher is brought to the foreground.
- The launcher becomes the active Windows window.
- The query input receives keyboard focus.
- The user can immediately begin typing.
- The first typed character is correctly delivered to the query input.
- Existing query text, selection, and reset behavior remain consistent with the EGUI implementation.

This must work when another application currently owns foreground focus.

### Scenarios to investigate

- Initial launcher activation.
- Global hotkey activation.
- Restoring a previously hidden launcher.
- Repeated show/hide cycles.
- Activation while another application has foreground focus.
- Activation after interacting with another launcher plugin.
- Activation following minimization, where applicable.
- Activation across Windows virtual desktops, consistent with the established launcher behavior.
- Activation during rapid consecutive hotkey presses.

### Implementation requirements

Inspect the existing EGUI implementation to determine how it handles foreground activation and query input focus.

Trace the equivalent GPUI activation lifecycle, including:

- Global hotkey dispatch.
- Application-level activation.
- Native Windows window visibility.
- Native foreground window activation.
- GPUI window activation.
- Query input focus handles.
- Deferred focus operations and event-loop timing.
- Window creation versus restoration.
- Existing focus management and keyboard navigation infrastructure.

Distinguish between native Windows foreground activation and GPUI's internal input focus. Both must be correct for immediate typing to work reliably.

Prefer supported GPUI APIs and existing project abstractions wherever possible.

Where necessary, use narrowly scoped Windows-specific integration consistent with the existing application architecture.

Avoid:

- Arbitrary sleep-based focus workarounds.
- Repeated foreground activation polling.
- Unnecessary always-on-top behavior.
- Simulated keyboard or mouse input as a production focus workaround.
- Focus stealing unrelated to explicit launcher activation.
- Changes that regress EGUI behavior.
- Unnecessary changes to shared hotkey semantics.
- Broad architectural refactoring unrelated to the defect.

Ensure the launcher does not continually reclaim query focus while the user is intentionally interacting with another launcher control or plugin.

### Acceptance criteria

The milestone is complete when:

- Explicit launcher activation reliably requests foreground activation.
- The GPUI query input receives focus as part of the activation lifecycle.
- Immediate keyboard input is routed to the query field.
- Repeated activation and restoration do not introduce focus regressions.
- Existing keyboard navigation and hotkey behavior are preserved.
- The implementation is supported by appropriate automated regression coverage wherever feasible.
- Available native runtime verification has been performed.
- Any remaining manual verification requirements are explicitly documented.

If native desktop verification is unavailable, complete the implementation and all feasible automated verification, record the limitation, and mark the milestone as awaiting manual runtime confirmation rather than falsely claiming full verification.

Treat this as a bounded, high-priority usability milestone. Do not allow it to expand into an unrelated window management redesign.

Commit and push the completed focus fix before proceeding with the existing goal.

## 4. Resume the existing GPUI parity goal

After addressing Priority Zero, automatically resume the existing milestone sequence.

Do not wait for user confirmation unless a genuine blocker requires intervention.

Continue working toward full EGUI equivalence, prioritizing:

- Functional plugin completeness.
- Reliable keyboard-first interaction.
- Existing hotkey behavior.
- Floating and docked plugin window behavior.
- Context menu equivalence.
- Correct state management.
- Existing configuration compatibility.
- Reliable application and plugin lifecycle behavior.
- Daily-driver usability.

Use the active goal documentation to determine the exact remaining scope and milestone priorities.

Favor completing coherent functional areas over repeatedly polishing already functional areas.

Do not introduce new features unrelated to the existing goal unless they are necessary to achieve established parity requirements.

## 5. Agent orchestration and delegation

Follow the configured OpenCode agent hierarchy.

### Orchestrator responsibilities

The orchestrator is primarily responsible for:

- Goal coordination.
- Milestone scheduling.
- Complexity classification.
- Agent delegation.
- File ownership coordination.
- Integration.
- Centralized verification.
- Acceptance decisions.
- Git operations.
- Blocker resolution.

The orchestrator should not perform substantial implementation or repository exploration when an appropriate specialist can perform that work more economically.

Keep orchestration overhead low.

### Specialist routing

Use the configured agents according to their intended responsibilities:

- `explorer`: Repository investigation, implementation discovery, dependency mapping, and diagnostic evidence gathering.
- `planner`: Bounded implementation planning and milestone decomposition when existing plans are insufficient.
- `bulk_implementer`: Mechanical migrations, repetitive implementation, straightforward parity work, and routine tests.
- `implementer`: Nontrivial but bounded implementation milestones.
- `complex_implementer`: Architectural integration, difficult shared-state changes, native Windows integration, and complex cross-module work.
- `escalation_implementer`: Persistent blockers and difficult defects that require stronger reasoning.
- `reviewer`: Correctness, regression risks, acceptance criteria, and coherent implementation review.

Use the lowest suitable implementation tier.

For the Priority Zero focus milestone, begin with inexpensive exploration and diagnostic gathering. Route the implementation according to the actual complexity discovered.

Do not automatically assign every Windows-specific issue to the most expensive implementation tier.

### Escalation

Escalate only when justified by:

- Demonstrated implementation complexity.
- Failed approaches supported by new diagnostic evidence.
- Architectural or cross-module constraints.
- Persistent correctness issues.
- Unresolved technical blockers.

Avoid repeatedly assigning the same failed approach to different agents without additional evidence.

## 6. Parallel execution

Maintain up to six concurrent subagents where supported and beneficial.

Parallelize independent work whenever practical.

Before assigning concurrent implementation work:

- Establish explicit file ownership.
- Identify shared interfaces and dependencies.
- Prevent overlapping edits.
- Establish expected implementation outputs.
- Coordinate integration order.

Avoid unnecessary serialization of independent milestones.

Do not create additional Git worktrees or development branches unless explicitly authorized by the existing goal or user.

Centralize changes to shared infrastructure when concurrent modifications would create conflicts.

Concurrency is a maximum, not a target. Do not create unnecessary agents merely to fill available execution slots.

## 7. OpenCode execution capabilities and limitations

OpenCode may not have access to the same native desktop interaction, screenshot capture, computer-use, or GUI automation capabilities available in Codex.

Determine actual capabilities rather than assuming either full access or no access.

Use available tools to accomplish as much implementation and verification as possible, including:

- Repository inspection.
- Source code modification.
- PowerShell and terminal commands.
- Git operations.
- Cargo builds and checks.
- Automated tests.
- Static analysis.
- Existing application diagnostic infrastructure.
- Existing Windows automation scripts.
- Programmatic window inspection.
- Application logging.
- Process inspection.
- Native Windows API diagnostics where appropriate.

Where safe and supported, use existing or narrowly scoped diagnostic utilities to inspect:

- Window visibility.
- Foreground window ownership.
- Window activation state.
- Focused controls.
- Application process state.
- Relevant activation and focus events.

Do not assume that successfully launching an executable proves its GUI behavior is correct.

Do not attempt to bypass operating system security restrictions, unavailable permissions, or interactive desktop isolation.

Do not install substantial new automation frameworks solely to compensate for unavailable computer-use capabilities without explicit authorization.

### Verification classification

Clearly distinguish between:

1. **Implemented** — the required code changes exist.
2. **Statically verified** — compilation and relevant static checks pass.
3. **Automatically verified** — applicable automated tests pass.
4. **Runtime verified** — the actual application behavior has been observed or measured.
5. **Manual verification pending** — behavior requires user interaction or unavailable desktop capabilities.

Never fabricate screenshots, runtime observations, user interactions, or successful verification results.

A lack of native GUI interaction should not prevent continued implementation of unrelated milestones.

If a milestone cannot be fully runtime verified:

- Complete all feasible implementation.
- Complete all available automated verification.
- Document the exact unverified behavior.
- Provide a concise manual verification procedure.
- Preserve the milestone's pending verification status.
- Continue with independent work.

Only stop the overall goal when the missing capability genuinely prevents meaningful further progress.

## 8. Build and test efficiency

Follow existing repository build and verification conventions.

Prefer:

- Targeted checks during implementation.
- Targeted regression tests during defect resolution.
- `cargo nextest` where supported by the repository.
- Batched verification after coherent implementation groups.
- Existing fast-development build profiles and commands.
- Reuse of compiled artifacts.
- Reuse of existing diagnostic evidence.

Avoid:

- Full application rebuilds after every minor edit.
- Repeated workspace-wide test runs without justification.
- Multiple simultaneous heavy Cargo processes.
- Unnecessary clean builds.
- Repeatedly rebuilding identical test executables.
- Repeating expensive verification already performed against unchanged code.

Centralize heavy Cargo verification through the orchestrator.

Where native application testing is available, reuse a consistent test executable location and filename.

Do not sacrifice meaningful acceptance coverage merely to reduce build frequency.

## 9. Review and acceptance

Review coherent implementation batches rather than automatically reviewing every trivial change in isolation.

Perform earlier reviews for:

- Shared infrastructure changes.
- Native Windows integration.
- Hotkey and focus management.
- Cross-module state management.
- High-risk architectural changes.
- Changes with significant regression potential.

The reviewer should evaluate actual changes against established acceptance criteria rather than generate redundant implementation plans.

Reuse prior review findings and diagnostic evidence.

Resolve material correctness issues before accepting a milestone.

Avoid review loops focused solely on stylistic preferences or speculative future improvements.

## 10. Documentation and progress tracking

Reuse the existing goal and tracking documents.

Maintain compatibility with both Codex and OpenCode so that development can be resumed from either environment without reconstructing the goal.

Continue using applicable existing documents, including:

- `CODEX_GOAL*.md`
- `CODEX_KICKSTART*.md`
- `PROGRESS.md`
- `CHECKPOINTS.md`
- `GOAL_REGISTER.md`
- `VALIDATION_LOG.md`

Do not create OpenCode-specific duplicates of existing goal documentation.

Keep updates concise and factual.

Record:

- Completed milestones.
- Current implementation state.
- Relevant architectural decisions.
- Verification results.
- Pending manual verification.
- Genuine blockers.
- Next actionable milestones.

Avoid repeatedly rewriting unchanged planning information or generating extensive narrative summaries.

Documentation should support execution and checkpoint recovery, not become a significant development workload of its own.

## 11. Git and checkpoint policy

Preserve the active development branch and existing repository remote configuration.

Create coherent commits at meaningful implementation checkpoints.

After every successful commit:

1. Push the commit to GitLab using the existing configured GitLab destination.
2. Confirm whether the push succeeded.
3. Record any push failure accurately.

Do not automatically push to GitHub unless separately authorized.

Do not modify remote configuration, rewrite history, force-push, or perform destructive Git operations without explicit authorization.

If GitLab authentication or connectivity fails, preserve local commits and continue safe local development where practical. Retry at a later meaningful checkpoint and clearly report any unpushed commits.

Maintain a repository state that can be resumed from another development computer or agent environment.

## 12. Usage optimization

The primary optimization metric is accepted development progress per unit of model usage, not raw execution speed.

Minimize:

- Orchestrator token consumption.
- Repeated repository exploration.
- Redundant planning.
- Duplicate diagnostic work.
- Excessive agent handoffs.
- Unnecessary high-reasoning model usage.
- Repeated full-context reviews.
- Excessive documentation generation.
- Unnecessary full builds.

Delegate substantial work to specialists with appropriately bounded context.

Provide agents with precise file scopes, acceptance criteria, known constraints, and relevant diagnostic evidence.

Reuse existing plans rather than requesting new plans for already understood work.

Track useful indicators where available:

- Accepted milestones.
- Implementation tier distribution.
- Escalation frequency.
- Rework frequency.
- Verification cost.
- Orchestration overhead.

Do not spend substantial additional model usage merely measuring model usage.

## 13. Autonomous continuation

Continue autonomously until:

- The existing development goal is complete.
- A genuine technical blocker prevents meaningful further progress.
- Required user authorization is unavailable.
- The execution environment prevents further safe implementation.
- The user explicitly requests a stop or checkpoint.

Do not stop merely because:

- A milestone has been completed.
- A commit has been created.
- A review has passed.
- A build has succeeded.
- A native GUI behavior requires later manual confirmation.
- An independent milestone can be started.
- A progress document has been updated.

At each completed checkpoint, identify the next highest-value actionable milestone and proceed.

## 14. Begin execution

Start by recovering the current repository and goal state.

Then:

1. Investigate the GPUI launcher foreground activation and query focus defect.
2. Delegate and implement the bounded focus fix.
3. Perform all feasible verification.
4. Document any remaining native GUI verification requirements.
5. Commit and push the focus fix to GitLab.
6. Resume the existing GPUI parity goal.
7. Continue autonomously through the remaining milestones.

Do not return only a proposed plan.

Begin actual repository investigation, delegation, implementation, and verification immediately.