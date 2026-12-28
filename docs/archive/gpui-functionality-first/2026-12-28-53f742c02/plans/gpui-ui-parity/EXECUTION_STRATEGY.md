# GPUI migration execution strategy

[EXECUTION.md](EXECUTION.md) is the shared operational authority, including
[startup and recovery](EXECUTION.md#mandatory-startup-and-resumption).
Continue from [STATUS.md](STATUS.md), preserve the
[master goal](../../CODEX_GOAL_GPUI_UI_PARITY.md), follow the
[egui replication directive](EXECUTION_DIRECTIVE.md), [Windowing](DAILY_DRIVER_WINDOWING.md),
[visual parity](VISUAL_PARITY.md), and [validation](VALIDATION_STRATEGY.md)
contracts. This document supports role, infrastructure and verification
decisions; consult only applicable sections.

## Continue the existing migration

Use STATUS for the active package, next action, owners and pending checks.
Follow [user priorities](USER_PRIORITIES.md), affected
[maturity](PLUGIN_MATURITY_REGISTER.md) and
[readiness](DAILY_DRIVER_READINESS.md) criteria, and the relevant
[matrix](PARITY_MATRIX.md) rows. Preserve one canonical engine and a complete
egui fallback. Do not infer progress or acceptance from old snapshots.

## Balanced agent allocation

Use the configured roles for approved work and retain the named owner through
corrections and verification handoff. Do not reassign completed discovery or
duplicate work without new evidence. For Codex, follow [AGENTS.md](../../../AGENTS.md#agent-orchestration-and-escalation)
and the active project and role TOML files. Verify effective runtime support
before claiming a profile is active. OpenCode uses its own roles, model
settings and permissions in `.opencode/agents/`.

| Codex role | Assignment |
| --- | --- |
| Coordinator | Own priority, scheduling, integration, shared resources, native verification, acceptance and Git |
| `explorer` | Perform bounded read-only discovery |
| `planner` | Resolve architectural decisions, dependencies and ambiguous handoffs |
| `bulk_implementer` | Apply established patterns, focused regressions and mechanical changes |
| `implementer` | Implement well-defined nontrivial work with bounded ownership |
| `complex_implementer` | Own genuinely complex architecture, shared infrastructure or high-risk changes |
| `verification_worker` | Run assigned diagnostics and authorized checks within shared slots |
| `documentation_worker` | Maintain assigned records and draft checkpoints |
| `routine_reviewer` | Independently review ordinary low-risk batches |
| `reviewer` | Review architecture, shared state, Windows lifecycle, input authority and elevated risks |
| `escalation_implementer` | Apply an alternative specialist approach justified by blocker evidence |
| `advanced_implementer` | Investigate difficult blockers that warrant deeper analysis |
| `final_escalation_implementer` | Take a distinct, evidence-backed independent final approach |

Route evident high-risk lifecycle, structural GPUI, focus/input authority,
MkMacro control flow or command bus changes directly to `complex_implementer`.
Cross-component scope alone does not justify escalation. Prefer a bounded
correction by the current owner when new evidence supports it. Carry forward
the diff, diagnostics, failed approaches and a concrete new hypothesis.
Never assume a role change increases reasoning effort or changes the model.

Use one owner for overlapping domains, shared files and uncommitted
dependencies. Parallelize only independent packages with disjoint component
and file ownership, stable inputs and deterministic integration. Follow the
[execution limits](EXECUTION.md) for concurrency and the shared Cargo and
native desktop slots.

## Prioritize infrastructure and broader coverage

Inspect actual consumers and existing contracts before extracting
infrastructure. Prefer established working precedents and deliver the feature
through its real owner. Broadly reusable priorities are:

- Global hotkeys, visibility, foreground restoration, virtual desktops, native
  placement and window lifecycle.
- Shared attached/native utility hosting, retained state and safe Dock/Pop Out.
- Keyboard navigation, focus, Escape, Jump Mode, accessibility and native input.
- GPUI Kit components, editors, tables/lists, menus, dialogs and confirmations.
- Typed command dispatch, plugin admission, result activation and universal actions.
- Canonical Settings, checked persistence and preservation of unrelated data.
- Background ownership, cancellation, progress, retirement and Activity Center.

Extract abstractions only for concrete consumers or established requirements.
Keep substantial GUI families in their own modules with retained views and
clear ownership. Use the main frontend for coordination, not as a home for
unrelated domain behavior. Address large render-tree stack pressure through
independently rendered components/child views, not by increasing the normal
main-thread stack. For each family, map existing hosts, editors, selection,
filtering, writers, confirmations, cancellation, keyboard/accessibility and
focus/geometry services before introducing new shared infrastructure.

Fix cross-cutting defects at their owning boundary. Distinguish blockers,
cross-family regressions, isolated defects, deferred polish and
environment-limited evidence. Give each deferred criterion an owner and
acceptance condition; continue safe independent work.

## Select coherent GUI batches

The coordinator selects batches from STATUS, priorities, dependencies and the
affected source. Reuse prior source references, tests and receipts. Group
related features where shared contracts and verification justify it; split
when dependencies, ownership, risk or link cost require it. Preserve G00–G26
scope and record dependency-driven departures in the appropriate status
record. Related families include structured text formats, clipboard tools,
file operations, preview/apply workflows, Notes/Markdown, calculation/table
tools, dashboards and automation authoring.

## Schedule around compilation boundaries

Identify affected Cargo packages and targets before expensive linking.
Establish shared interfaces before dependent frontend work; keep
frontend-local changes in their existing owner. Recent shared-library and
launcher test links have ranged from seconds for warm launcher-only work to
many minutes for fresh shared test units. Use recorded measurements rather
than assuming a fixed cost.

Batch compatible lower-risk increments for one linked verification run, while
checking high-risk boundaries immediately. Aim for a few coherent increments
between expensive shared-library builds when risk and backlog allow. Preserve
profile, toolchain, features, flags, target directory and cache unless a
measured need requires a change. Keep one heavy Cargo process and stable inputs.
Do not run a full suite or release build without an explicit gate or concrete
risk.

## Migration passes

| Pass | Objective |
| --- | --- |
| A · Daily-driver implementation | Bring P0 workflows and applicable primary-tool floating/native transitions to Stage 3 or higher. |
| B · Dashboard and frequent features | Prioritize Dashboard/editor/widgets, then remaining P1 workflows. |
| C · Broad functional coverage | Bring P2/P3 families to their applicable implementation stages. |
| D · Daily usage feedback | Once GPUI is used regularly, prioritize observed defects. |
| E · Complete parity | Finish secondary flows, controls, companion windows and deferred interfaces. |
| F · Final acceptance | Close original functional, native, accessibility, performance, compatibility, lifecycle and delivery gates. |

Keep advanced companion windows in full parity; ordinary primary-tool floating
and native transitions belong in Pass A. At each target, record actual
functionality, gaps, safety and pending checks, then continue with the next
eligible priority. Do not defer foundational requirements or mark a GUI
accepted without its required evidence.

## Functional implementation

Inspect the relevant egui implementation and map controls, modes, state,
actions and side effects. Implement real GPUI workflows using authoritative
domain operations, commands, data and persistence. No empty shell, mock data or
nonfunctional control counts as implementation. Add meaningful focused tests;
use scoped locked `fast-dev` checks for affected binaries/libraries where
appropriate. Record tests as written, type-checked or executed according to
actual results. Keep functional status separate from runtime acceptance.

## Grouped verification, refinement and acceptance

Before linking, select affected targets and verify that Nextest selectors match
a nonzero intended set. Inspect relevant test-only features/imports and compile
only affected targets. Combine focused selectors by package/target and reuse
the linked binary while source, configuration and fixtures remain unchanged;
record compile, link and test execution separately when measured.

Where practical, build one native candidate per coherent batch and use that
same artifact for related egui and GPUI scenarios. Compare outcomes to the
recorded baseline, not just to the other new frontend. Group related native
captures and corrections without mutating active build inputs. Preserve
separate evidence for implementation, automated checks, native behavior,
visual comparison and formal acceptance. Reopen only criteria affected by
later changes; preserve still-applicable evidence.

Parameterize recurring Windows cases by frontend, route, fixture and expected
effects. Keep disposable data, process ownership, geometry/DPI/theme and
artifact identity explicit. Maintain a bounded native replay queue when desktop
access is unavailable; do not claim acceptance from headless tests.

## Verify high-risk changes at the affected boundary

Immediately verify changes affecting startup/shutdown, shared service
ownership, persistence or data loss, destructive operations, native window or
foreground authority, hotkeys/input, synchronization, cancellation/threading,
unsafe Rust/Windows FFI, resource lifetimes, dependent architecture, or
regressions that stop meaningful testing. Use grouped linking for independent
low-risk presentation changes. Resolve ordinary compiler/test failures
promptly and choose the narrowest check that proves the owning boundary.

## Preserve visual and functional verification

Follow [EXECUTION_DIRECTIVE.md](EXECUTION_DIRECTIVE.md) and
[VISUAL_PARITY.md](VISUAL_PARITY.md) for egui replication and comparison. The
primary paired baseline is 1516 × 937 physical pixels at matched scaling and
equivalent state; compact/minimum-size checks supplement it. Preserve stable
top-centered Search, independent floating tool layers and scrolling, focus,
navigation, autocomplete and Jump Mode. Keep visual and native acceptance
separate from automated state/engine results.

## Investigate build performance at an existing checkpoint

Use existing receipts or the next already-required representative build; do
not create a broad build experiment. Measure effective compiler/linker
settings, shared compilation/code generation, debug information, CPU/memory,
parallelism, incremental behavior, storage, and dependency/crate cost where
available. Separate measurements from unknowns. Preserve the current profile
and cache while comparing one controlled change at a time; adopt only a
meaningful measured gain that preserves behavior and debugging.

Recorded Windows MSVC evidence: Folder Size report-effects linking took about
1,500 s on 815 fresh units; a subsequent warm launcher-only File Lock host
build took 24 s. Another required File Lock report-effects build took about
656 s; sampled `link.exe`/compiler observations did not establish standalone
link time or attribute I/O/paging. This supports shared-library batching and
cache reuse, not speculative linker, storage or job-count changes. See
[Folder Size effects](CHECKPOINTS.md#g10-checked-folder-size-report-actions),
[warm File Lock host](CHECKPOINTS.md#g10-remembered-file-lock-dock-and-pop-out),
and [File Lock report effects](CHECKPOINTS.md#g10-checked-file-lock-snapshot-and-executable-actions).

## Record progress and coordinate ownership

Follow [DOCUMENTATION_PROTOCOL.md](DOCUMENTATION_PROTOCOL.md): update affected
matrix/status/evidence records only at coherent checkpoints and keep
implementation, test, native, visual, acceptance and blocker states distinct.
Record material rework, escalation, build counts/timings and available usage
receipts in their existing authoritative records; do not create a parallel
ledger or infer subscription use from token totals/prices.

**Policy review observation.** Two account-wide seven-day samples moved from
43% to 44% within one reset window and provided no per-role attribution. They
cannot attribute usage to this migration or a model/checkpoint. The user's
approximate 54% orchestrator observation remains unverified by those samples.
Treat measured accepted work per available allowance as a diagnostic, never a
quota; preserve safety and required verification.
