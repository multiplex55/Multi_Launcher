# Multi_Launcher — GPUI Documentation, Context and Workflow Optimization

## Mission

Continue the existing GPUI parity development goal.

Before beginning the next substantial implementation milestone, perform a bounded documentation, context-management, and workflow optimization pass.

The objective is to maximize accepted development progress per unit of model usage by reducing redundant instructions, duplicated status tracking, unnecessary historical context, repeated repository exploration, and documentation maintenance overhead.

Preserve the complete existing GPUI parity goal, architectural decisions, user priorities, acceptance criteria, verification evidence, and cross-environment resumability.

This is a workflow optimization, not a reduction in product scope or correctness requirements.

## 1. Establish a safe checkpoint

Before modifying documentation:

- Inspect the current branch, HEAD, working tree, outstanding changes, and active worker ownership.
- Complete or safely checkpoint active implementation work.
- Preserve all user changes.
- Identify the current authoritative goal and continuation state.
- Inspect the configured GitLab destination.
- Preserve the existing branch and remote configuration.
- Record the pre-optimization commit SHA for recovery.

Do not create a new development branch or worktree unless explicitly authorized.

Do not modify application source code during the documentation consolidation checkpoint.

## 2. Audit actual context consumption

Delegate a bounded documentation audit to the explorer or another economical specialist.

Inspect:

- Root AGENTS.md and applicable nested instructions.
- Codex and OpenCode agent definitions.
- OpenCode slash commands and configuration.
- Active GPUI goal and kickstart documents.
- docs/plans/gpui-ui-parity/.
- Current status, parity, maturity, readiness and goal registers.
- Checkpoint and validation logs.
- Individual GUI specifications.
- Historical documentation.
- Scripts, tests, configurations and links that reference these documents.

Measure where practical:

- File counts and sizes.
- Approximate token footprints.
- Repeated instructions.
- Duplicated status information.
- Documents loaded automatically.
- Documents required by startup instructions.
- Documents that are only useful for targeted retrieval.
- Historical records that are no longer operationally relevant.

Do not load every historical document into model context merely to audit its existence.

Prefer deterministic filesystem inspection, targeted searches, heading extraction, reference analysis and bounded reads.

Do not consume substantial model usage attempting to calculate exact token savings.

## 3. Establish one authoritative record per fact

Consolidate active GPUI documentation around the following responsibilities:

- GOAL.md: Canonical product scope, requirements, priorities, invariants and final acceptance requirements.
- STATUS.md: Current continuation point, active ownership, unfinished work, next actions and pending verification.
- EXECUTION.md: Shared orchestration, delegation, verification, documentation and Git workflow.
- PARITY_MATRIX.md or an equivalent canonical register: Implementation and acceptance status for each feature and criterion.
- DECISIONS.md: Material architectural decisions and rationale.
- BLOCKERS.md: Current actionable blockers.
- EVIDENCE_INDEX.md or an equivalent searchable index: References to actual verification evidence.

Use existing filenames where retaining them is materially safer or more compatible.

The exact directory structure is secondary to eliminating competing authoritative records.

Do not duplicate feature status across multiple independently maintained documents.

Where additional registers contain unique ownership, discovery, dependencies or requirements, preserve those facts in the appropriate canonical record or targeted reference.

## 4. Consolidate execution policies

Inspect and reconcile overlapping instructions in:

- AGENTS.md
- CODEX_GOAL_GPUI_UI_PARITY.md
- CODEX_GPUI_RESUME.md
- CODEX_KICKSTART_GPUI_UI_PARITY.md
- OPENCODE_KICKSTART_GPUI_PARITY.md
- OPENCODE_Change_Models.md
- EXECUTION.md
- EXECUTION_DIRECTIVE.md
- EXECUTION_STRATEGY.md
- DOCUMENTATION_PROTOCOL.md
- Relevant agent definitions

Extract unique controlling requirements before consolidating or archiving any document.

Preserve all current user-approved workflow decisions.

Retain separate Codex and OpenCode model configurations, permissions and environment-specific capabilities.

Move common execution policies into one shared authoritative record.

Keep environment-specific instructions limited to genuine differences between Codex and OpenCode.

Do not silently change model assignments, security permissions, product requirements or acceptance gates.

## 5. Reduce automatically loaded instructions

Aggressively condense the root AGENTS.md.

Target approximately 8 KB or less where practical.

Retain essential:

- Engineering standards.
- Rust architectural requirements.
- Shared-engine ownership.
- EGUI compatibility.
- Source-of-truth rules.
- User data and configuration protection.
- Git safety.
- Testing expectations.
- Delegation and scope discipline.
- References to applicable specialized instructions.

Move detailed procedures into targeted reference documents where appropriate.

Do not duplicate the entire GPUI goal or orchestration policy in AGENTS.md.

Inspect nested instruction files and avoid unnecessarily repeating inherited instructions.

Condense OpenCode agent definitions so each contains its unique role responsibilities, routing constraints, permissions and output expectations.

Shared policies should have one authoritative location rather than being copied into every specialist definition.

Ensure each agent still receives the instructions necessary to operate correctly.

## 6. Implement tiered context loading

### Tier 1 — Always-loaded context

Limit routine global context to:

- Concise repository instructions.
- Applicable nested instructions.
- Assigned agent definition.
- Essential shared policies.

### Tier 2 — Active goal context

The orchestrator may load:

- Canonical goal.
- Current status.
- Shared execution policy.
- Relevant parity register rows.
- Active blockers.

Do not require full historical recovery on every warm continuation.

### Tier 3 — On-demand context

Retrieve only relevant sections of:

- Individual GUI specifications.
- Technical contracts.
- Historical checkpoints.
- Validation evidence.
- Architectural decisions.
- Archived plans.
- Source discovery records.
- Git history.

Do not recursively read all linked documents merely because they are referenced.

Expand context only when an actual requirement, dependency, ambiguity, contradiction or verification obligation justifies it.

## 7. Compact historical checkpoint and validation records

The existing CHECKPOINTS.md and VALIDATION_LOG.md are substantially larger than necessary for routine context recovery.

Preserve their historical content and evidence.

Implement a bounded active record or index that references historical entries without requiring full-file reads.

Where appropriate:

- Archive older checkpoint and validation sections.
- Split evidence into independently retrievable records.
- Preserve stable milestone IDs.
- Preserve test commands, results, timings, binary identities, review decisions and commit references.
- Preserve references to screenshots and other evidence.
- Update links and consumers affected by relocation.
- Maintain a deterministic lookup mechanism for historical records.

Do not delete unique verification evidence merely because the corresponding code exists in Git.

Do not mark unverified functionality as accepted.

Do not move large historical logs into a different file and then require agents to read that file automatically.

## 8. Make STATUS.md a true continuation document

Reduce STATUS.md to approximately 6 KB or less where practical.

It should contain only:

- Current development branch.
- Latest relevant checkpoint.
- Current implementation phase.
- Active or interrupted work.
- Highest-priority actionable milestones.
- Current blockers.
- Pending native verification.
- Relevant dependencies.
- Exact next actions.
- References to detailed acceptance and evidence records.

Do not retain an ever-growing narrative of completed work in STATUS.md.

Move completed historical entries into the appropriate evidence or historical records.

The current status document must remain sufficient for both Codex and OpenCode to resume development without reconstructing the entire project history.

## 9. Consolidate parity and maturity tracking

Inspect the existing:

- PARITY_MATRIX.md
- PLUGIN_MATURITY_REGISTER.md
- DAILY_DRIVER_READINESS.md
- GOAL_REGISTER.md
- GUI_INVENTORY.md
- GUI_ROUTE_CROSSWALK.md

Identify duplicated status fields and overlapping feature inventories.

Preserve unique requirements, stable GUI IDs, control-level criteria, parent-child relationships, dependencies, ownership and source discovery information.

Establish one canonical source of current implementation and acceptance status.

Maintain distinct fields or equivalent states for:

- Not implemented.
- Implementation in progress.
- Implemented.
- Automated verification.
- Native runtime verification.
- Visual verification.
- Full acceptance.
- Blocked or revalidation required.

Preserve the semantics of existing acceptance states.

Do not collapse partial or unverified implementation into a generic completed status.

Where useful, implement a small deterministic script or machine-readable register to retrieve relevant rows and generate progress summaries.

Avoid introducing a new database, external service or substantial tooling dependency solely for documentation management.

## 10. Preserve useful individual specifications

Retain individual GUI specifications when they contain unique information about:

- EGUI behavior.
- Controls and child dialogs.
- Source locations.
- Native window behavior.
- State ownership.
- GPUI implementation requirements.
- Acceptance scenarios.
- Known regressions.

These documents are on-demand implementation references, not mandatory global context.

Where a specification mixes current requirements with lengthy historical implementation narratives, separate or compact those narratives without losing unique requirements or evidence.

Do not discard completed discovery work that would subsequently need to be repeated.

## 11. Use Git for implementation history

Treat Git as the authoritative record of source changes and commit history.

Use targeted Git commands to recover:

- Recent implementation changes.
- Relevant file history.
- Commit scope.
- Previous source state.
- Checkpoint ancestry.
- Differences between development snapshots.

Do not duplicate every source change in multiple Markdown narratives.

Commit messages should concisely identify the affected feature and meaningful change.

Retain explicit documentation for information Git does not establish, including acceptance results, user requirements, architectural rationale and pending verification.

Avoid self-referential checkpoint commits whose only purpose is to record their own commit SHA.

## 12. Optimize specialist handoffs

Every specialist assignment should contain only the context necessary for the assigned work:

- Milestone ID.
- Objective.
- Owned files.
- Relevant acceptance criteria.
- Required technical contracts.
- Known constraints.
- Relevant prior diagnostic evidence.
- Dependencies.
- Verification requirements.
- Expected return format.

Do not instruct every worker to independently recover the entire GPUI development history.

The orchestrator owns global goal recovery, priority selection, shared coordination and integration.

Workers should inspect relevant source and tests and request additional context only when justified.

Reuse approved plans and diagnostic findings.

Avoid redundant planner invocation for established implementation patterns.

## 13. Simplify kickstart and resume entry points

Preserve compatibility with:

- Codex Desktop.
- OpenCode Desktop.
- Existing OpenCode /kickstart command.
- Existing GitLab checkpoint workflow.

Reduce Codex and OpenCode kickstart documents to concise entry points that reference the canonical goal, current status and shared execution policy.

Keep only necessary environment-specific differences in each entry point.

Preserve the existing OpenCode kickstart path where practical:

docs/OPENCODE_KICKSTART_GPUI_PARITY.md

Ensure the existing invocation remains operational:

/kickstart docs/OPENCODE_KICKSTART_GPUI_PARITY.md

Do not require the user to paste large execution prompts repeatedly.

## 14. Establish documentation budgets

Use the following soft budgets:

- AGENTS.md: Approximately 8 KB.
- STATUS.md: Approximately 6 KB.
- Active checkpoint index: Approximately 5 KB.
- Active validation index: Approximately 5 KB.
- Combined shared execution policies and kickstart wrappers: Approximately 20 KB.
- Routine specialist handoff: Approximately 500–1,500 tokens where practical.

These are optimization targets, not reasons to remove essential requirements.

Exceed a budget when unique controlling information genuinely requires it, and prefer moving detailed reference material into targeted documents.

Do not impose arbitrary size limits on complete product requirements or useful technical specifications.

## 15. Preserve breadth-first GPUI development

Retain the previously approved OpenCode implementation strategy.

OpenCode should prioritize:

- Broad functional GPUI parity.
- Mechanical migrations.
- Missing plugin functionality.
- Shared infrastructure.
- Automated regression coverage.
- Batched compilation.
- Coherent implementation reviews.

Codex Desktop remains available for comprehensive native runtime and visual verification.

Preserve pending first-keystroke launcher activation verification and all other outstanding native acceptance requirements.

Do not regress or defer known foundational correctness defects.

Maintain honest distinctions between implemented, automatically verified, runtime verified and fully accepted functionality.

## 16. Validate the optimized workflow

Before accepting the documentation optimization:

- Review all removed or consolidated controlling instructions.
- Confirm that unique product requirements remain represented.
- Confirm that outstanding acceptance criteria remain represented.
- Confirm that active blockers and pending verification are preserved.
- Confirm that historical evidence remains retrievable.
- Validate affected relative links and stable references.
- Inspect scripts, tests and tooling for references to relocated documents.
- Validate OpenCode configuration and agent definitions if changed.
- Confirm that Codex and OpenCode can recover the same continuation state.
- Confirm that existing slash commands remain usable.
- Review the complete documentation diff.

Use an independent reviewer for the final consolidation review.

Do not run a full application build solely because Markdown files changed, unless repository tooling or tests establish a genuine requirement.

Run appropriate targeted documentation, configuration or tooling checks.

## 17. Report measurable results

Produce a concise report containing:

- Previous and updated active documentation footprint.
- Previous and updated mandatory startup context estimates.
- Files consolidated.
- Files archived.
- Redundant status records eliminated.
- Unique requirements and evidence preserved.
- Remaining large on-demand documents.
- Verification performed.
- Any compatibility limitations.
- Expected workflow improvements.

Clearly distinguish measured file-size reductions from estimated token savings.

Do not claim actual model usage reductions without corresponding usage evidence.

Do not create a large new permanent report that recreates the documentation overhead being eliminated.

## 18. Commit, push and resume

Commit the documentation and context optimization as a separate coherent checkpoint.

Immediately push the commit to GitLab using the existing explicit GitLab destination and branch policy.

Verify the remote contains the committed SHA.

Do not modify remotes, force-push, rewrite history or push to unrelated branches.

After completing the optimization, resume the existing GPUI development goal from its current continuation point.

Apply the optimized context-loading and delegation policies immediately.

If configuration changes require an OpenCode restart, record the requirement and continue safely wherever possible.

Do not stop development merely because the optimization milestone is complete.

Do not turn documentation optimization into a prolonged independent project.

Begin actual repository inspection and implementation of this optimization at the next safe execution boundary.