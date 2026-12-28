# Codex Kickstart — GPUI functionality-first transition (Phases 0, A–D)

## Mission and explicit authority

Continue Multi Launcher on the existing GitLab migration branch, not a new goal, rewrite, or branch. Deliver a native GPUI daily driver with existing egui functionality accessible and working, using the same backend and a near-identical recognizable UI. The user authorizes this migration scheduling and documentation consolidation, including archiving superseded GPUI policy Markdown, updating conflicting migration-specific instructions, and continuing without another plan approval. No authority to alter unrelated product features, model assignments, permissions, remote configuration, history or user data.

- Repository: https://gitlab.com/Multiplex55/multi_launcher
- Branch: `feat/gpui-ui-parity`
- Preparation reference: [a68147fa1f7f6321a90c99291e67b592ec7316d3](https://gitlab.com/Multiplex55/multi_launcher/-/commit/a68147fa1f7f6321a90c99291e67b592ec7316d3), 2026-12-28, G06 recovery/system membership and stale macro retirement. Never reset to this SHA.
- Reference inventory: 91 Windows built-in providers (13/51/27 at current stages 1/2/3), 19 P0 workflows (15 daily-driver functional), G00–G26, 219 GUI criteria/specification files, 76 existing visual-evidence index files. All are historical planning inputs, not acceptance claims. Reconcile newer checkout and evidence.
- Keep egui default for ordinary launch and selectable fallback; one frontend per process; existing native GPUI Kit, shared typed command bus, sessions, stores, effects and Windows services. Do not replace working routes.
- User expects near-identical screen structure, especially Settings, and other unmatched egui screens. Functionality is the first throughput target, not a waiver of visual parity. Use the existing screen inventory and captures; match structure while building each view, compare remaining material gaps in grouped visual passes. No pixel-perfect forensic work or redundant screenshot loops.
- Radial runtime/designer/children and radial-specific mouse integration are lowest priority; Clipboard History is also deferred. Ordinary mouse gestures are a separate P0 workflow; no radial dependency on their ordinary path.

## Installation and execution map

This ZIP contains seven Markdown files **at the root of the ZIP**. Extract directly into repo `docs/` (not a nested docs directory). The three original package files are revised in place; the four new pass files are separate execution packets.

| Path relative to repo | Purpose |
|---|---|
| docs/CODEX_KICKSTART_GPUI_UI_PARITY.md | Entry point; Phase 0 and autonomous continuation |
| docs/FUNCTIONALITY_FIRST_POLICY.md | Sole normative GPUI execution policy |
| docs/POLICY_RECONCILIATION.md | Exact Phase 0 archive/retain/edit map; installation-only |
| docs/PASS_A_FUNCTIONALITY_FIRST.md | All 91 providers, P0 cross-cutting workflows, batches |
| docs/PASS_B_BEHAVIORAL_PARITY.md | Remaining ordinary/secondary behavior and structural parity |
| docs/PASS_C_NATIVE_INTEGRATION.md | Grouped native, integration, compatibility and regression checks |
| docs/PASS_D_VISUAL_PARITY_DELIVERY.md | Screen inventory, remaining near-identical presentation, delivery and low-priority tail |

Do not install duplicate copies under `docs/plans/gpui-ui-parity/`. Existing records stay at their established paths. This package is an instruction set, not a replacement for actual repository evidence.

## Mandatory startup and resumption

At a new session inspect root and applicable nested AGENTS.md, Git state, active processes/workers and current STATUS.md. Read this Kickstart, policy and the reconciliation map once; read only the relevant pass/contract/record sections afterward. Use current checked-out code as egui behavioral reference, existing committed baseline and tests as evidence; do not pull unrelated master changes into the migration.

Run in the repository (PowerShell on MUX; adapt quoting only as needed):

```powershell
git status -sb
git rev-parse HEAD
git branch --show-current
git branch -vv
git remote -v
git remote get-url --push --all origin
git ls-files docs
git log -10 --oneline
```

Identify the actual GitLab remote (currently expected origin); verify fetch and push URLs against the repository; redact credentials in receipts. Fetch the **existing** branch only. For a verified origin, `git fetch origin refs/heads/feat/gpui-ui-parity:refs/remotes/origin/feat/gpui-ui-parity`. Compare local and fetched SHAs using `git rev-list --left-right --count HEAD...origin/feat/gpui-ui-parity` and ancestry. Fast-forward only if safe, no dirty-file collision; preserve local ahead commits. If the branch is wrong, stop mutation until the existing branch can be safely selected without losing work. If diverged or unrelated, do not reset, force, rebase, auto-merge unrelated histories or create a replacement branch; preserve and report. Do not fetch/push GitHub by default.

The user may have extracted this package into a dirty working tree. Treat these seven files as intentional input; do not discard other changes or blindly stage everything. The old committed kickstart can be recovered with `git show HEAD:docs/CODEX_KICKSTART_GPUI_UI_PARITY.md` even after extraction, but only committed content is recoverable that way. Investigate any newer/uncommitted version before moving or overwriting it. Finish or preserve active G06 work at its next safe checkpoint. Never kill unknown processes or interfere with another active session.

Inspect trusted .codex/config.toml and relevant .codex/agents/*.toml and runtime thread support. Confirm the existing four-thread settings; preserve configured models, permissions and profiles. Inspect .opencode only where shared references require it. Confirm available tools, Windows Rust/Cargo/SDK/linker and native controller on transferred machines. No docs-only rebuild.

## Phase 0 — required bounded migration of the migration policy

Execute [POLICY_RECONCILIATION.md](POLICY_RECONCILIATION.md) in full before dispatching A. This is a real repository change, not an additional planning discussion.

1. Snapshot actual branch, SHA, remote, dirty state, remaining acceptance, active ownership and unrun verification. Inspect the last relevant diff and records. No rediscovery of already inventoried providers/screens.
2. Archive the specifically named old policies and redundant wrappers/trackers under `docs/archive/gpui-functionality-first/<UTC-date>-<short-base-sha>/` preserving original relative paths; recover pre-extraction committed files from Git as needed. Keep operationally necessary product contracts, inventories and evidence in place. Extract still-live gates/next actions before archiving anything. Phase 0 does not restart maturity or acceptance.
3. Reconcile root/nested AGENTS, actual .codex prompt text, OpenCode migration wrappers/commands, goal and active records as directed. Remove old operative rules; one policy, not competing appended policies. Keep non-GPUI engineering rules, model/effort/service tiers, permissions and non-migration settings.
4. Create an archive manifest in the archive folder; map old paths/anchors, preserved scope, links, and source SHA. Repair active references or use justified thin compatibility stubs only for hard-coded consumers. Preserve all evidence, screenshots, and existing test receipts. Do not open/archive unrelated projects or delete user work.
5. Seed independent A/B/C/D and visual state in the existing registers (not a new live ledger). Resolved memberships, completed primary flows, valid captures and prior focused tests carry forward. Mark unknown applicability as pending; do not inflate stages or convert all rows to not-started. Record exact latest HEAD and remaining G06 gap, four P0 physical/native blockers, active work, next batch and evidence references in STATUS. No giant documentation churn.
6. Review docs-only diff and links; verify policy references, archive counts, 91 identifiers, 19 gates, 219 criteria and 27 goals still accounted for (update counts if current source differs). Check no source changes were accidentally staged. Commit Phase 0 as a separate coherent checkpoint, e.g. `docs(gpui): adopt functionality-first A-D execution and archive superseded policies` and push as below. Record transition base and actual committed path; never claim a self-referential SHA in its own commit. Mark Phase 0 installed in STATUS. Do not rerun Phase 0 on subsequent sessions unless there is a new conflict.

## Execute immediately after Phase 0

Proceed from current STATUS and PASS_A_FUNCTIONALITY_FIRST.md. At each batch choose up to four independent substantial owned packages; dispatch actual missing behavior, not already working features. Do not require a planner and reviewer per small slice. Prioritize P0 and especially Settings visual structure, then broader coverage. Perform necessary immediate risk checks. B, C and D may do enabling work early if a primary workflow needs it; no low-value B/D optimization may stall unrelated A coverage. P4 is a tracked low-priority tail, not a precondition to ordinary daily-driver readiness. Complete all nondeferred scope first, then address P4 as resources permit under D; do not claim full parity with deferred criteria.

Use the policy's selection, test, handoff, evidence, archive and push rules. One heavy Cargo process and one native desktop controller. Batch 5–10 compatible low-risk increments per costly link where practical; don't chase quotas. Workers do not independently commit, push or launch builds/replays. Coordinator integrates and pushes each coherent checkpoint to the verified GitLab URL using explicit branch refspec; no force, no GitHub mirror push. Keep working through independent tasks on verification/access blockers; a real blocker must have evidence and a smallest safe next step.

At compaction or warm restart use STATUS and changed paths, current pass and relevant source/tests/evidence only. End only on user stop, resource/environment exhaustion, no independently runnable work, or the actual D delivery gate. Do not simply finish a document review and wait for another prompt.
