# OpenCode — Agent Configuration and Throughput Optimization

Continue the currently active Multi_Launcher development goal. Do not reset the goal, discard existing progress, or regenerate the implementation plan.

At the next safe execution boundary, perform the following bounded configuration optimization before continuing development.

## 1. Update OpenCode agent configuration

Inspect the existing `.opencode/agents/` directory, `opencode.json`, and any other applicable OpenCode configuration files.

Modify the existing OpenCode agent definitions to use the following model allocation:

| Agent | Model | Reasoning effort |
|---|---|---|
| Orchestrator | GPT-6.2 Sol | Low |
| Explorer | Luna | High |
| Planner | Luna | High |
| Bulk implementer | Luna | High |
| Implementer | Luna | High |
| Complex implementer | Astra 6.3 | Medium |
| Escalation implementer | Astra 6.3 | High |
| Reviewer | GPT-6.2 Sol | Low |

Verify the actual model identifiers and supported reasoning variants against the installed OpenCode version and configured provider.

Do not invent model identifiers or silently substitute unavailable models. If a requested model or reasoning variant is unavailable, retain the closest appropriate existing configuration and document the discrepancy.

Preserve all existing agent responsibilities, permissions, acceptance criteria, and architectural constraints unless explicitly modified by this prompt.

Do not modify the `.codex/` directory or Codex Desktop's configuration. OpenCode and Codex should retain separate model profiles while sharing the same development workflow.

## 2. Permanently optimize orchestration throughput

Update the OpenCode orchestrator and relevant specialist agent instructions to incorporate the following policies.

### Primary optimization objective

Maximize accepted implementation progress per unit of model usage.

Prioritize functional completeness and development throughput over unnecessary planning, documentation, architectural refinement, or coordination.

### Orchestration overhead

- Target approximately 10–20% of total model consumption for orchestration where measurable and practical.
- Delegate substantial repository exploration to the explorer.
- Delegate substantial implementation to implementation specialists.
- Delegate substantive code review to the reviewer.
- Avoid having the orchestrator independently repeat specialist work.
- Keep coordination messages, milestone handoffs, and progress summaries concise.
- Avoid repeatedly loading unchanged planning and tracking documents.
- Reuse existing diagnostic evidence and specialist findings.
- Do not consume substantial additional usage merely to measure usage.

### Implementation routing

- Route mechanical migrations, repetitive changes, and straightforward parity work to the bulk implementer.
- Route bounded nontrivial implementation to the standard implementer.
- Route genuinely complex architectural and cross-module work to the complex implementer.
- Reserve the escalation implementer for persistent blockers or difficult technical problems.
- Use the lowest suitable implementation tier.
- Escalate based on concrete evidence rather than speculative complexity.
- Avoid repeatedly retrying failed approaches without new diagnostic information.

### Parallel execution

- Prefer three to four active subagents during normal operation.
- Retain a maximum of six concurrent subagents.
- Increase concurrency when independent work is available and file ownership can be safely separated.
- Reduce concurrency when work is tightly coupled or context duplication would outweigh the benefit.
- Establish explicit file ownership before concurrent implementation.
- Avoid unnecessary worktrees, branches, and overlapping edits.
- Assign coherent implementation batches rather than excessively granular tasks.

### Planning efficiency

- Reuse existing approved plans.
- Do not invoke the planner for straightforward implementation work.
- Do not regenerate milestone plans when acceptance criteria and implementation direction are already established.
- Request bounded planning only when meaningful ambiguity or architectural complexity exists.

### Review efficiency

- Batch reviews across coherent implementation groups.
- Perform earlier reviews for high-risk shared infrastructure, native Windows integration, and architectural changes.
- Avoid repeated review cycles for stylistic or speculative improvements.
- Preserve all existing correctness and acceptance requirements.

### Build and verification efficiency

- Centralize heavy Cargo operations.
- Permit only one heavy Cargo build or test process at a time.
- Prefer targeted checks and targeted regression tests during implementation.
- Prefer nextest where supported by the repository.
- Batch broader verification at meaningful checkpoints.
- Reuse existing build artifacts.
- Avoid unnecessary clean builds.
- Avoid repeating successful verification against unchanged code.
- Preserve existing fast-development build conventions.

### Documentation efficiency

- Reuse existing goal, progress, checkpoint, and validation documents.
- Do not create redundant OpenCode-specific tracking documents.
- Update documentation at meaningful checkpoints.
- Keep documentation factual, concise, and sufficient for cross-environment recovery.
- Avoid maintaining multiple redundant representations of the same milestone state.

## 3. OpenCode-specific execution strategy

Treat OpenCode primarily as a high-throughput implementation and automated verification environment.

Prioritize:

- GPUI functional parity.
- Plugin implementation.
- Mechanical migrations.
- Routine defect resolution.
- Repository exploration.
- Automated regression coverage.
- Shared infrastructure implementation.

Use available native Windows diagnostics and runtime verification capabilities wherever practical.

If native GUI interaction or visual verification is unavailable:

- Complete all feasible implementation.
- Perform all available automated verification.
- Record the precise outstanding manual verification requirements.
- Preserve the distinction between implementation completion and runtime acceptance.
- Continue with independent milestones.
- Leave sufficient evidence for subsequent verification through Codex Desktop.

Do not repeatedly attempt unavailable computer-use capabilities.

Do not reduce correctness or functional parity requirements merely to increase throughput.

## 4. Validate and persist configuration changes

Before accepting the configuration changes:

- Validate all modified YAML frontmatter and JSON configuration.
- Verify compatibility with the installed OpenCode version.
- Verify agent names and model references.
- Verify that existing slash commands remain operational.
- Verify that agent delegation remains available.
- Verify that existing permissions and security boundaries are preserved.
- Inspect the configuration diff for unintended changes.
- Determine whether the running session can reload the modified agent definitions and model assignments.

Do not expand permissions, change authentication, modify API credentials, or weaken security policies.

Commit the configuration changes as a separate coherent checkpoint and immediately push the commit to GitLab using the existing repository configuration.

## 5. Apply changes without unnecessary interruption

Apply the new throughput and delegation policies immediately within the current session.

Where OpenCode supports safely reloading agent definitions, use the supported mechanism at a safe execution boundary.

Do not terminate the application, forcibly restart the OpenCode process, or interrupt active implementation agents.

If the modified model assignments require a new session or application restart:

- Persist the configuration changes.
- Clearly record which changes are active and which require a restart.
- Continue the existing development goal using the improved behavioral policies wherever possible.
- Do not falsely claim that the new model assignments are active.
- Inform the user at the next meaningful checkpoint that a restart is recommended.

Do not stop development solely because a configuration reload is pending.

## 6. Resume the existing development goal

Immediately resume the active GPUI parity development goal after completing this bounded configuration optimization.

Preserve the current development branch, existing milestones, acceptance criteria, and checkpoint history.

Preserve the launcher foreground activation and query input focus milestone as Priority Zero if it remains incomplete.

Continue autonomously, delegate aggressively but economically, and automatically push every successful commit to GitLab.

Do not return only a configuration proposal. Implement the configuration changes, validate them, commit them, and continue actual development.