# Documentation and progress protocol

## One fact, one authoritative record

Follow [EXECUTION.md](EXECUTION.md) for operations. Maintain the compact continuation, affected acceptance rows and actual verification receipts. Update supporting records when their own facts change. Preserve historical checkpoints, specifications, captures and evidence. Retrieve relevant sections by stable ID or source reference and avoid copying checklists or replaying entire histories.

| Record | Required maintained content |
| --- | --- |
| EXECUTION | Primary operational policy and role-specific recovery |
| STATUS | Single compact current continuation, active ownership, unfinished work, blockers and next action |
| README | Navigation and links to current records |
| REQUIREMENTS | User scope, controlling clarifications, explicit changes |
| DAILY_DRIVER_WINDOWING | User’s ordinary window and workspace contract and its acceptance scenarios |
| SOURCE_BASELINE | Planning reference and actual execution baseline; source/env differences |
| GUI_INVENTORY | Stable GUI IDs, parent/children, routes, modes, owner goal, discovery status |
| PARITY_MATRIX | Control/behavior requirement IDs, implementation and evidence, gaps |
| CORE_CONTRACTS | Real authoritative owners, contracts, adapter obligations and extraction map |
| FRONTEND_SELECTION | Parse/default/saved choice, existing-instance response, switch and recovery |
| DESIGN_SYSTEM | Recorded visual decisions, density, text/theme scales and visual acceptance |
| COMPONENT_MAPPING | Kit mappings, custom components, accessibility/input ownership |
| GOAL_REGISTER | Goal dependencies, ownership, checkpoint IDs and actual stage |
| EXECUTION_STRATEGY | Supporting guidance for matching work to roles, infrastructure and verification |
| PROGRESS | Historical reports and scope context. Derive current counts and denominators from the matrix |
| VALIDATION_STRATEGY | Relevant targets/filters, native requirements, broader-run triggers |
| VALIDATION_LOG | Exact commands, selected tests/counts, timings, binary/commit and real result |
| PERFORMANCE | Equivalent baseline/candidate measurements, practical budgets, differences |
| KNOWN_ISSUES | Baseline defects vs migration regressions; evidence and owner |
| DECISIONS | Rationale, alternatives where material, implications, date/owner |
| CHECKPOINTS | Retained checkpoint history and evidence references |
| BLOCKERS | Proven blocker, attempts, available independent work, smallest next step |
| FINAL_ACCEPTANCE | Every original criterion against final candidate and actual delivered state |
| gui/<id>.md | Complete individual GUI spec and acceptance |
| goals/<id>.md | Goal-specific implementation packets and actual checkpoint state |
| reviews/<id>.md | Bounded reviewer snapshot, findings, remedies and disposition |
| evidence/<id>.md | Reproducible scenario and safe evidence references |

Per-GUI records and evidence/review logs are created when their contents are known. Templates are available; do not create hundreds of empty instances. The initial top-level files contain real policy and preparation state, not fabricated execution receipts.

## Status model

Use stages Not started, Specified, In implementation, Implemented, Validation pending, Accepted. Track blocker separately so the last achieved stage is not lost. A goal may contain accepted GUI records and a blocked native criterion; it is not fully accepted.

Record source candidates separately from confirmed inventory entries. Count GUIs only after consistent granularity is decided: parent surfaces, independently operable children, and modes must have explicit relationships. Do not count one Rust file as one GUI.

Count implemented and accepted GUI IDs; report pending required checks, known regressions, blocked work and revalidation. Percentages require a denominator and an explanation that coverage is not effort. If discovery increases scope, update it openly.

## Evidence and invalidation

Every acceptance assertion links the relevant criterion, scenario/test, actual result, binary/commit identity and review decision. Group checks when one real scenario proves several criteria. Do not duplicate expensive scenarios for bookkeeping.

Later core/focus/component/theme/toolkit/persistence changes require impact analysis. Reopen affected criteria; retain evidence that remains applicable. At final reconciliation, explain whether the recorded scenario ran on the final candidate or why intervening changes do not invalidate it.

## Session and commit boundaries

At meaningful checkpoints or before interruption, refresh [STATUS.md](STATUS.md) with the current branch and checkpoint, working-tree changes, owners, exact next action, dependencies, blockers and checks still owed. STATUS is the single continuation point for both Codex and OpenCode, including after transfer, compaction or interruption. Kickstarts, resume/model wrappers and historical checkpoint snapshots must link to STATUS, not maintain a competing current state. Keep acceptance decisions in [PARITY_MATRIX.md](PARITY_MATRIX.md) and append actual commands, results, candidate identities and applicable measurements once in [VALIDATION_LOG.md](VALIDATION_LOG.md). Link these records from the continuation. Avoid a new entry for an unchanged handoff or compaction.

Delegate bounded documentation and evidence preparation where useful. Give each canonical file a single writer. The coordinator confirms evidence and acceptance, integrates the changes and records the GitLab push and verification outcome under the [checkpoint procedure](EXECUTION.md#verification-and-checkpoints). Keep allocation, accepted outcomes, material rework and available usage evidence in the same receipts under the [measurement policy](EXECUTION.md#efficiency-measurement).

Do not create endless commits to store a commit's own hash in itself. A tracked checkpoint can identify its predecessor and label; resolve its actual resulting SHA in the next record/final report.

Genuine stops require the current repository AGENTS stall-report location and fields. Link that report from BLOCKERS; do not create a competing operational ledger.
