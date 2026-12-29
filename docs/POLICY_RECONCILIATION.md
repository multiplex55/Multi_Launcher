# Phase 0 — executable archive, reconciliation and retention map

**Installation-only.** Current policy: [FUNCTIONALITY_FIRST_POLICY.md](FUNCTIONALITY_FIRST_POLICY.md). This file is not a second execution policy. Archive superseded GPUI policies, not evidence or unrelated work. The exact paths below are based on the GitLab tree at a68147fa1f7f6321a90c99291e67b592ec7316d3. At runtime use latest checked-out committed tree and actual dirty state. Never overwrite newer work, reload old model policies or assume path counts have not changed.

## 1. Safe archive transaction

1. Confirm startup checks from Kickstart. Record actual pre-transition SHA, latest verified GitLab SHA, existing pending worker/build/native ownership, proposal counts and dirty paths. Stop concurrent writers before moving files. Preserve user edits and previously untracked files.
2. Archive root is `docs/archive/gpui-functionality-first/<UTC-date>-<short-pre-transition-SHA>/`. Within it preserve original paths relative to docs (e.g. `plans/gpui-ui-parity/EXECUTION.md`). No recursive move of `docs/` and no deletion of its whole subfolders. Leave existing docs/archive intact. Never overwrite archive files; choose a distinct checkpoint suffix if collision. Do not put active policies inside archive.
3. For each move/copy inspect current file, references, headings, unique contracts, records and external script/automation consumers. Move unchanged historical contents using git mv or equivalent safe move. For rewritten files preserve prior committed text in archive first (git show exact pre-transition SHA:path is appropriate when the user extracted a replacement). If a prior local edit is present, preserve it separately and reconcile, not discard. Review archive manifest of old path → archive path → new authoritative location, historical source SHA, content/hash or line count and unique rules migrated.
4. Update active links and operative references to new policy/pass or retained technical contract. For historical original links retain provenance; for archival-relative links either resolve to moved destinations, update a navigational link without changing substantive receipt, or document the original GitLab SHA/path resolution in manifest. If a script, stable deep link or external workflow actually requires an old filename, use only a tiny compatibility stub with required headings/links OR migrate that consumer; no duplicate rules. Do not leave broken live links or blanket rewrite historical receipt content. Verify relative links from retained docs and new wrappers, including anchors that matter; don't attempt to repair unrelated pre-existing historical links.
5. No app source/test fixture changes during this phase (documentation plus migration instruction text only). No Cargo build. Do not regenerate baseline or rewrite register content from this package. Preserve the exact numbers and stages in repo; verify the real counts and changed status at the new head.

## 2. Explicit archive moves (existing files at the preparation ref)

Move superseded files below after extracting required current facts. Paths are relative to repo root. Archive original text; links should indicate historical status.

| Move out of active docs | Replacement or unique content to preserve |
|---|---|
| docs/CODEX_GPUI_RESUME.md | Single entry Kickstart + STATUS. Preserve unique warm/cold recovery details in policy if not already covered. Only a compatibility stub if a real consumer needs it. |
| docs/OPENCODE_Change_Models.md | Historical wrapper, not new configuration authority. Preserve current config, no model changes; migrate references to policy. |
| docs/TEMP.md | Obsolete optimization prompt; its relevant context/cleanup rules now in this package. Inspect for unrelated or unfinished user requests first. |
| docs/OPENCODE_KICKSTART_GPUI_PARITY.md | Archive original; replace with short forwarding entry at same path only if OpenCode slash commands/consumers need it. Keep OpenCode capability/verification differences in that entry, no separate migration policy. |
| docs/plans/gpui-ui-parity/EXECUTION.md | Startup, order, ownership, build, push, continuity replaced by Kickstart/policy/Pass C. Archive old rule set; replace hard-coded anchors only as needed. |
| docs/plans/gpui-ui-parity/EXECUTION_DIRECTIVE.md | Superseded replication-first/sequencing. Stable Windows test applications and disposable fixture rules carried into Pass C/policy; retain any newer unique safety rules. |
| docs/plans/gpui-ui-parity/EXECUTION_STRATEGY.md | Role routing, balanced allocation and batch sizes now in policy. Legacy passes, sequence and visual requirements retired. |
| docs/plans/gpui-ui-parity/VISUAL_PARITY.md | Replace screenshot-guided prerequisites and old mandatory visual family closes with Pass D plus preserved existing captures. Product appearance target is near-identical egui, especially Settings. |
| docs/plans/gpui-ui-parity/VALIDATION_STRATEGY.md | Pass C replaces scheduling and supplies target/fixture/stack rules. Preserve unique test selectors, Windows lifecycle/timeout rules and safety criteria not captured in Pass C as targeted historical technical reference; move any needed operative detail to Pass C. |
| docs/plans/gpui-ui-parity/DOCUMENTATION_PROTOCOL.md | One-fact/one-record rules now in policy. Preserve unique evidence applicability and acceptance criteria in their authoritative registers. |
| docs/plans/gpui-ui-parity/PACKAGE_MANIFEST.md | Historical preparation manifest; new package map in Kickstart. |
| docs/plans/gpui-ui-parity/PROGRESS.md | Extract any unreconciled live work/next action into STATUS and relevant registers; archive historical narrative with links, not a second progress ledger. |
| docs/plans/gpui-ui-parity/KNOWN_ISSUES.md | Merge still-open distinct facts and evidence pointers into BLOCKERS, preserving original wording in archive; don't mark hazards resolved by moving the file. |
| docs/plans/gpui-ui-parity/archive/PLUGIN_MATURITY_TOTALS.md | Move nested legacy archive into the new docs/archive tree preserving provenance (only if not already intentionally referenced as historical); no change to actual current register totals. |
| docs/plans/gpui-ui-parity/archive/PROGRESS-history.md | Same historical move; do not concatenate into STATUS. |
| docs/plans/gpui-ui-parity/archive/STATUS-2026-12-17.md | Same historical move; never resume from it. |

Also inspect docs/plans/execution/standalone/gpui-daily-driver-stabilization/stalls/20261219T232125Z.md, 20261226T205920Z.md and docs/plans/execution/standalone/gpui-ui-parity/INTEGRATION_STATUS.md, stalls/2026-11-24T02-38-19Z.md, 20261226T220400Z.md, 20261228T132815Z.md. These are evidence, not superseded policy. Preserve at existing paths if still required by AGENTS/stall tooling or relevant unresolved gates; otherwise move historical copies preserving indexing and link resolution. Never archive a still-live integration ledger until unique active facts transferred to STATUS/BLOCKERS and any tooling reference reconciled. Do not move unrelated doc trees.

## 3. Active package (seven files at docs root)

Keep the seven supplied files at docs/ as named in Kickstart. Do not copy FUNCTIONALITY_FIRST_POLICY.md into the old plan folder. Recover and archive old committed docs/CODEX_KICKSTART_GPUI_UI_PARITY.md before its replacement if not already preserved. If newer policy duplicates are present at docs/plans/gpui-ui-parity/FUNCTIONALITY_FIRST_POLICY.md or other paths, inspect and reconcile newer material, archive duplicates and link to root policy. Phase 0 map stays as an installation receipt/reference; no routine reading after completion. Use one current Kickstart; optional legacy forwarders are non-normative.

## 4. Explicit keep and reconcile (necessary current records)

All paths in this table under docs/plans/gpui-ui-parity/ unless root path stated. Do not replace these with empty templates or copies from an older ZIP.

| Keep in place | Mandatory reconciliation |
|---|---|
| docs/CODEX_GOAL_GPUI_UI_PARITY.md | Archive prior committed version, retain full scope/G00–G26 and original product invariants; revise conflicting order to A–D, near-identical structure tolerance and P4 D tail; replace old policy references and remove competing scheduling rules. Do not erase pending criteria. |
| STATUS.md | One concise current continuation section: branch/base/current verified remote (with time), active pass/batch/owners, pending checks, blockers, next action, archival manifest. Preserve historical context in archive if shortening; keep stable deep links or map them. |
| PLUGIN_MATURITY_REGISTER.md | Keep all exact IDs, stages, targets, dependencies and evidence; add independent primary state or compact per-ID delta section with A priorities and deferred flags; no automatic promotion. |
| DAILY_DRIVER_READINESS.md | Preserve 19 P0 gates, their existing evidence and required Windows scenarios. Update ordering only; A implementation can advance around unavailable verification. |
| PARITY_MATRIX.md | Keep all GUI rows, acceptance/visual/native/accessibility evidence and stable anchors; add concise B/C/D delta/disposition only when needed. No reset, deletion or fake acceptance. |
| GUI_INVENTORY.md | Canonical screen inventory, sources, owners, nested children. Use as D backlog and A/B structural reference; add missing discovered surfaces only. |
| GUI_ROUTE_CROSSWALK.md | Matching route/Panel/Jump/geometry/plugin crosswalk; refresh only affected entries. |
| GOAL_REGISTER.md | Preserve G00–G26 owners and real dependencies; replace stage-gated per-goal activation text with A–D independent batching. Original goals remain addressable, not a serial implementation queue. |
| BLOCKERS.md | Preserve active risks, inherited issues, exact failed/unrun actions and real environment blockers; merge remaining known issues. Close only on actual evidence. |
| VALIDATION_LOG.md | Authoritative detailed verification receipts and citations, preserve existing anchors. Append concise affected new results. |
| CHECKPOINTS.md | Historical detailed checkpoints, preserve paths and anchors used by the registers. Do not duplicate all receipts from VALIDATION_LOG. |
| EVIDENCE_INDEX.md | Small targeted retrieval index, not a live status ledger. Keep or archive only if every live pointer is replaced; avoid reindexing all screenshots. |
| FINAL_ACCEPTANCE.md | Keep pending gates and actual dispositions; revise policy references and cosmetic tolerance explicitly, not functional correctness. Explicitly distinguish deferred P4 from complete original parity. |
| USER_PRIORITIES.md | Preserve user-specific P0–P4 scope/order and stage definitions; update with Settings visual priority, radial-specific tail, independent A–D scheduling and no old Pass E. |
| REQUIREMENTS.md | Preserve full original user product contract; update controlling clarifications to near-identical egui and breadth-first order. Historical quoted scope remains labeled as such. |
| CORE_CONTRACTS.md | Preserve actual engine boundaries and extraction decisions; no new architecture campaign. |
| FRONTEND_SELECTION.md | Preserve default egui, explicit selectors, data/lifecycle/restart/single instance contracts. |
| DAILY_DRIVER_WINDOWING.md | Preserve dock/undock, independent windows/hosts, geometry, state and focus; remove any obsolete serial stage prerequisite. |
| DESIGN_SYSTEM.md | Keep structural tokens/mapping and existing findings as technical reference; align to D visual rubric, no screenshot-first gate. |
| COMPONENT_MAPPING.md | Keep current native Kit mapping and proven reuse paths. |
| PERFORMANCE.md | Preserve existing measurements/required comparison/method; no speculative optimizations. |
| SOURCE_BASELINE.md | Preserve original planning/execution SHAs and source map; append transition reference only if useful. |
| DECISIONS.md | Preserve prior decisions and append one compact policy transition decision with archive pointer, not a duplicate policy. |
| README.md | Rewrite as a concise index of active policy, STATUS, current registers, technical contracts and archived map. Remove competing execution text. |

The full existing `goals/G00-*.md` through `goals/G26-*.md`, 219 `gui/*.md`, and `evidence/` trees contain scope, production routes, child behaviors, reference images and verification facts. **Keep** as targeted technical/evidence references, not active policy or required startup context. Review individual goal/GUI files when touched and label superseded workflow/sequence instructions historical, using the current policy. Preserve reviews and templates when actual contract/evidence or tooling references require them; if optional/obsolete, archive `reviews/*.md` and `templates/*.md` together with original paths and repair references. Do not replace per-screen specs by a new huge duplicate inventory. Retain non-GPUI docs needed for unrelated engineering.

## 5. Root/runtime instruction reconciliation

- `AGENTS.md`: Replace references to archived EXECUTION, EXECUTION_DIRECTIVE, DOCUMENTATION_PROTOCOL and old phase ordering with docs/FUNCTIONALITY_FIRST_POLICY.md + STATUS. Keep general engineering, ownership, repository approval rules, fixture safety, GitLab-only push, stack and stall report rules. Treat the user's supplied A–D kickstart as approval for bounded implementation packages, not a request for approval per small batch. For GPUI, coordinator continues independent packages autonomously after checkpoints; reconcile any generic "do not start another milestone" wording without changing unrelated goals. Clarify near-identical visuals, dynamic scheduling within effective runtime capacity, one heavy Cargo process and one native Windows desktop controller, 5–10 compatible low-risk increments. Replace "speed secondary" only for GPUI with maximize accepted functionality per wall-clock and allowance without compromising correctness.
- Inspect applicable nested AGENTS.md, .codex/config.toml (developer_instructions only if contradictory), .codex/agents/*.toml, .opencode/agents/*.md, .opencode/commands/*.md, README-OPENCODE.md and other actual references; retain original model names, effort, service tier, permission and thread settings. Check the effective runtime limit at dispatch without imposing a project cap. Do not replace entire config or assume updated files reload active workers. New session should load current version; if not, report runtime mismatch and honor the effective runtime limit. OpenCode forwarding only if needed, using same policy and STATUS.
- Search active text/config for references to old filenames and terms: replication-first, screenshot-before-implementation, stage 4 before next family, Notes-first close, one implementation writer, 3–5 slices, Pass E, mandatory repeated replay, serial goal gates, old kickstarts. Inspect actual meaning (do not blindly replace a historical receipt, security rule or a technical invariant). Keep archive references distinguishable as history. Record residual compatibility paths and reason.

## 6. Phase 0 acceptance / checkpoint

- Seven new package files in docs root, old conflicting instructions archived under docs/archive, authoritative current records still usable, prior data and evidence untouched. Only active necessary Markdown remains (including referred technical/GUI/evidence files). No new redundant progress or plan ledgers.
- Verify actual 91 built-in IDs, 19 P0 workflows, 219 current GUI spec/criterion counts and 27 goals against current tree; if drift exists, account for changes without treating reference count as fixed. Every original retained row/anchor has a disposition/evidence pointer. Recover original old policy text and record moved file mapping in archive manifest.
- Review `git status --short`, `git diff --stat`, link/path checks, actual staged changes and `git diff --cached --check`. Check references from active AGENTS/runtime config to current policy. No app build or unrelated mutations. No unknown local edits staged. Commit and push per policy. Update STATUS to installed and dispatch first viable A packages immediately; no separate broad document optimization project.
