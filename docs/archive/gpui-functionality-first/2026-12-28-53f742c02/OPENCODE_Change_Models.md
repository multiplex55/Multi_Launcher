# OpenCode — Agent Configuration and Throughput Optimization

> **Compatibility path, not a configuration-change instruction.** The former
> model table and requested changes in this document are historical. Do not
> apply them to the current project configuration or treat them as the active
> allocation. Resume the goal from
> [STATUS.md](plans/gpui-ui-parity/STATUS.md) and follow the shared
> [execution policy](plans/gpui-ui-parity/EXECUTION.md).

## Current configuration authority

OpenCode model, reasoning variant, role mode, permissions and command routing
are owned by the current project runtime configuration: `opencode.json`,
`.opencode/agents/*.md`, and `.opencode/commands/*.md`. Codex uses its separate
`.codex/` configuration. Read and verify the active environment's current
settings and runtime overrides; neither this wrapper nor a prior configuration
receipt proves what an existing session loaded.

This development workflow does **not** authorize changing model assignments,
reasoning levels, service tier, permissions, authentication, credentials,
provider configuration, project settings or slash-command routing. Preserve
existing values. If a future task explicitly authorizes a configuration change,
first verify the installed OpenCode version, supported model identifiers and
variants, agent/command registration, and permission behavior. Do not silently
substitute a model or elevate permissions; report unsupported settings or
runtime limitations and obtain the required authority.

## Shared execution policy

Use [balanced agent allocation](plans/gpui-ui-parity/EXECUTION_STRATEGY.md#balanced-agent-allocation)
for responsibilities and routing. Use the shared startup procedure for
cross-environment recovery, verification slots, evidence, Git, and checkpoints.
Keep STATUS as the single continuation point; use historical wrappers only as
references.

OpenCode-specific runtime limitations and evidence levels are documented in the
[OpenCode Kickstart](OPENCODE_KICKSTART_GPUI_PARITY.md#3-opencode-specific-runtime-and-verification).
Verify actual available capabilities rather than assuming that model catalog
visibility proves account entitlement or that a command-policy prompt is an
operating-system security boundary. Preserve all existing approval and security
policies.
