# OpenCode workflow

Run OpenCode from the repository root. The project configuration selects the
orchestrator and defines named specialists and slash commands. See
[OpenCode configuration](.opencode/README.md) for model references, permissions
and runtime limitations. Existing sessions may retain their selected model and
agent. Reload or start a new session when needed, and verify actual model
availability in the connected provider.

Use `/kickstart path/to/GOAL.md path/to/KICKSTART.md` for an approved goal.
For GPUI, follow the [Kickstart](docs/CODEX_KICKSTART_GPUI_UI_PARITY.md),
[functionality-first policy](docs/FUNCTIONALITY_FIRST_POLICY.md) and current
[STATUS](docs/plans/gpui-ui-parity/STATUS.md). The orchestrator owns Git and
shared verification slots. Preserve configured models and permissions.
