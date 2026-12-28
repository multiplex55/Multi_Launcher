# Codex workflow port (OpenCode V2)

Extract into the repository root. Back up an existing `.opencode/` before
merging. OpenCode V2 watches configuration and agent/command files; use
`/reload` if a reload is needed. Existing sessions retain their selected agent
and model, so start a new session when you want to select the configured
orchestrator and `openai/gpt-6.2-sol#low`. The root model field does not retain a
variant. Run `/kickstart` with the goal and kickstart paths. Existing commands
are retained.

Named role prompts retain their role-specific responsibilities and defer shared
startup, implementation and verification policy to `AGENTS.md` and the active
[functionality-first policy](../docs/FUNCTIONALITY_FIRST_POLICY.md) for GPUI. Their current model and permission frontmatter is
preserved. The primary agent includes the Codex root instructions. The custom
`planner` is Sol Low; the built-in `plan` agent is configured for Sol High, and
built-in `general` for Sol Low. The orchestrator launches only named specialists.
Model availability and billing depend on the connected provider; no credentials
are included.

## Model allocation

| Role | OpenCode model reference |
| --- | --- |
| Orchestrator, planner, reviewer | `openai/gpt-6.2-sol#low` |
| Explorer, bulk implementer | `openai/gpt-6-luna#high` |
| Implementer | `openai/gpt-6-luna#max` |
| Complex implementer | `openai/gpt-6.3-astra#medium` |
| Escalation implementer | `openai/gpt-6.3-astra#high` |

The requested Luna High allocation for both `planner` and `implementer` conflicts
with the controlling runtime allocation, which requires Planner Sol Low and
Implementer Luna Max. Those existing model references are preserved; they are
not silently substituted. Other role allocations match the requested table.

The four-subagent GPUI limit, Git push policy, shared Cargo/native slots, and escalation
rules are prompt policies, not runtime locks or hooks. OpenCode permissions are
not Codex sandbox isolation: shell access can bypass edit restrictions, so
read-only agents deny shell apart from routine Git inspection. Workers deny Git
mutation by policy; the coordinator handles integration. No exact service-tier
or allowance-meter mapping is asserted.

The installed OpenCode CLI is v2.5.1. The project-scoped runtime API loaded all
eight custom roles (the orchestrator as primary, the seven specialists as
subagents) and registered `/kickstart`, `/plan-milestones`, and
`/review-milestone`. Only the orchestrator has custom subagent-launch
permissions. The runtime catalog reports `openai/gpt-6.2-sol`,
`openai/gpt-6-luna`, and `openai/gpt-6.3-astra` active with their configured
variants (`low`, `high`, `max`, and `medium`). Catalog resolution does not test
model inference or account entitlement. Verify models and permissions in the
target environment before unattended runs.

Sources: supplied Codex TOML and OpenCode Markdown archives;
https://opencode.ai/docs/agents/ ; https://opencode.ai/docs/commands/ ;
https://opencode.ai/docs/config/ ; https://opencode.ai/docs/models/ ;
https://opencode.ai/docs/permissions/ .
