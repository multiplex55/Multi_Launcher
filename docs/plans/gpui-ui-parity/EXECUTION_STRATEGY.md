# GPUI migration execution strategy

[The authoritative egui replication and execution directive](EXECUTION_DIRECTIVE.md) governs this migration.

Batch actual egui references and GPUI comparisons around coherent candidates using the [visual parity directive](VISUAL_PARITY.md).

Read and follow this strategy before planning, implementing, reviewing, verifying, or resuming any GPUI migration work. It governs infrastructure priorities, implementation and verification scheduling, batching, and build efficiency. The [Master Goal](../../CODEX_GOAL_GPUI_UI_PARITY.md) defines the objectives, full functional scope, and final acceptance. The [Kickstart](../../CODEX_KICKSTART_GPUI_UI_PARITY.md) defines initialization, resumption, and coordination. Repository [AGENTS.md](../../../AGENTS.md), nested instructions, and the current agent configuration govern repository engineering and agent conventions. Use the [Validation Strategy](VALIDATION_STRATEGY.md) for evidence design and record results in the [checkpoint ledger](CHECKPOINTS.md).

## Continue the existing migration

Resume the current checkpoint, branch and goal from the existing migration records. Use the [mandatory startup and resumption sequence](../../CODEX_KICKSTART_GPUI_UI_PARITY.md#mandatory-startup-and-resumption), including the authoritative [User Priorities](USER_PRIORITIES.md), [Daily-Driver Windowing](DAILY_DRIVER_WINDOWING.md), [Plugin Maturity Register](PLUGIN_MATURITY_REGISTER.md) and [Daily-Driver Readiness](DAILY_DRIVER_READINESS.md). Follow it through context compaction, agent or model replacement, session restart, new role assignments, checkpoint or milestone selection and interrupted work.

Deliver complete GUI-by-GUI parity with the egui application through official GPUI Kit. Preserve behavior, controls, workflows, configuration, data, the functional egui fallback, and a single authoritative shared engine. Implementation scheduling may change while the original scope, safety requirements, and final acceptance criteria continue to govern.

## Balanced agent allocation

Use actual configured subagents for substantive implementation and independent review. Delegate architectural planning when warranted. On resumption, confirm configured roles through a real assignment and collect its result before relying on the handoff. The orchestrator may make trivial integration edits and owns the shared build and native desktop. Diagnose and record any delegation failure before considering direct substantive implementation.

Maximize accepted milestones and verified capabilities per percentage point of weekly Codex allowance. Elapsed time is secondary. Spend more reasoning or compile longer when it improves verified outcomes within that allowance.

At restart, check the installed Codex version, trusted project and user configuration, current custom definitions and effective session overrides. Record any limits that the runtime cannot confirm or that require a client or thread restart. Retire obsolete agents and confirm that earlier source, build and desktop operations have ended. Keep permissions and deliberate Plan mode settings.

| Role | Model | Reasoning | Assignment |
| --- | --- | --- | --- |
| Orchestrator and unnamed subagents | `gpt-6.2-sol` | Low | Coordinate priorities, source ownership, Git, evidence and build scheduling |
| `planner` | `gpt-6.2-sol` | Low | Define bounded batches and identify shared boundaries, dependencies and verification |
| `implementer` | `gpt-6-luna` | Max | Implement nontrivial, well-defined milestones |
| `complex_implementer` | `gpt-6.3-astra` | Medium | Own bounded cross-component, architectural, shared-infrastructure or high-risk implementation |
| `explorer` | `gpt-6-luna` | High | Answer bounded routine repository questions read-only |
| `bulk_implementer` | `gpt-6-luna` | High | Deliver independent, well-specified migrations, focused tests and documentation |
| `escalation_implementer` | `gpt-6.3-astra` | High | Diagnose difficult ownership, persistence or native lifecycle failures using prior evidence |
| `reviewer` | `gpt-6.2-sol` | Low | Review bounded, stable diffs and acceptance evidence |

Prefer Luna for eligible established-pattern work without a percentage quota. Route structural GPUI work directly to `complex_implementer` at Astra Medium, including shared lifecycles, MkMacro control flow, focus and input authority, command bus changes, and cross-component ownership. Use `escalation_implementer` at Astra High for bounded difficult blockers with prior findings and diagnostics. Repeat a failed attempt at the same configuration only with a new diagnostic hypothesis, or use a justified bounded increase in supported reasoning. Reuse approved handoffs and prior discovery before starting another planner or explorer. Minimize polling and repeated context processing.

Use the default service tier, High reasoning in explicit Plan mode, and up to six concurrent subagents in addition to the orchestrator. Spawn agents when useful work and disjoint ownership justify it. Give each agent a concise scope, exact ownership, relevant contracts, done criteria and assigned checks. Use fresh workers for new assignments after a configuration update. Record configured settings separately from observed runtime settings and identify settings the client cannot confirm. Collect each handoff and retire the agent when the assignment ends.

The Planner and orchestrator may schedule parallel writers only for disjoint files and component ownership with independent inputs, deterministic integration and a stable snapshot for verification. Serialize work that depends on uncommitted changes or touches the same domain owner, persistence contract, runtime state, host lifecycle or common files. Examples include the root GPUI frontend, shared utility hosts, Cargo configuration and canonical ledgers. Establish common interfaces first, delegate independent feature modules where practical, and serialize shared integration. Keep one heavy Cargo process and one live desktop controller. The orchestrator coordinates integration, ledgers, commits, `git push origin HEAD` and checkpoint SHA verification on GitLab and GitHub in the existing checkout. Use origin for GitLab fetches and preserve remote configuration. Follow the [repository checkpoint push procedure](../../../AGENTS.md#best-effort-push-after-commits).

## Prioritize infrastructure and broader coverage

Address foundational blockers and reuse existing abstractions before extracting common infrastructure. Use Hash Generator and the implemented launcher and utility interfaces as references. Prioritize broadly applicable capabilities according to real dependencies.

- Global hotkeys, visibility, foreground restoration, virtual desktops, native placement, and window lifecycle.
- Shared floating attached, native popout, pinned, independent, and retained utility hosting. Reuse Hash's existing native transitions and preserve independent tool state.
- Keyboard navigation, focus, Escape, Jump Mode, accessibility semantics, and native interaction patterns.
- GPUI Kit components, layout, typography, sizing, styling, editors, tables, virtualized lists, filters, menus, dialogs, and confirmations.
- Typed command dispatch, plugin admission, result activation, and universal actions.
- Canonical Settings ownership, checked persistence, and preservation of unrelated data.
- Background ownership, cancellation, progress, retirement, and Activity Center integration.

Extract abstractions for actual consumers or established requirements. Keep substantial features in their own modules with retained views and clear ownership. Use the main frontend for application coordination. Large GPUI render trees have caused native stack overflows. Address that pressure through independently rendered components and child views while preserving the normal main-thread stack size.

For each new GUI family, identify which retained hosts, Kit editors, tables and virtual lists, selection and filtering controls, pickers, clipboard effects, checked writers, confirmations, previews, progress and cancellation, keyboard and Jump Mode routes, accessibility semantics, and window focus and geometry services already meet its needs. Share new infrastructure when concrete consumers establish its ownership and contract. Keep plugin-specific views focused on behavior unique to the feature.

Fix cross-cutting defects at the responsible boundary. Distinguish work that blocks implementation, cross-family regressions, isolated plugin defects, minor presentation work, environment-limited evidence, and deferred acceptance criteria. Give each deferred criterion an owner, explicit acceptance conditions, and a scheduled verification stage. Continue safe independent work while isolated or environment-dependent work waits. Group small control or appearance refinements after broader implementation when safe.

## Select coherent GUI batches

The Planner selects the highest appropriate incomplete workflow under the [user priority order](USER_PRIORITIES.md), grouping steps with concrete dependencies and shared infrastructure. A typical batch is three to five smaller surfaces or several meaningful increments of a substantial family. Adjust scope for complexity, safety and link cost. Use G00–G26 as the coverage and ownership ledger. Record every dependency-driven departure from preferred user order.

Examples include structured text with JSON, XML, and Regex. Clipboard History, Clipboard Modify, and Clipboard Snippets share clipboard workflows. File Search, Folder Size, File Locks, Duplicate Finder, and ZIP utilities share file operations. Diff, Batch Rename, and Search & Replace can share preview and apply controls. Notes and Markdown Studio share document workflows. Calculation Pad, converters, and table tools share input and data presentation. Dashboard and organizer widgets, screenshot and native overlays, and Automation, MkMacro, Radial Menu, and related authoring interfaces offer further families. Choose concrete batches from the source and documented dependencies.

## Schedule around compilation boundaries

Recent shared-library and launcher test builds have taken 12–30 minutes. Warm launcher-only test builds can take about 15–30 seconds. The Planner should use the actual affected packages and targets to order several related checkpoints where practical. Identify their shared-engine needs together, consolidate related library changes, and establish stable interfaces before multiple frontend consumers depend on them. Check those interfaces during development and verify high-risk shared boundaries before substantial dependent implementation. Keep frontend-only work within frontend targets when the existing ownership fits. Preserve one authoritative implementation and choose the architectural boundary on its merits.

Keep small, coherent commits. Related lower-risk increments may be compilation-checked and committed before one grouped linked verification run. Aim for two to five related increments between expensive shared-library builds when their dependencies, risk, complexity and verification backlog allow it. Run inexpensive launcher-only tests more frequently when they provide useful evidence. Apply the immediate verification requirements below at high-risk boundaries and record the outstanding checks for each unverified commit.

## Migration passes

| Pass | Objective |
| --- | --- |
| A · Daily-driver implementation | Bring P0 to Stage 3 or higher. Deliver applicable primary-tool floating and supported native transitions alongside ordinary workflows. After checked Temporary Files Clear, start with Hash hosting, a stateful editor and a concurrent representative tool, then roll out across the applicable set. |
| B · Dashboard and frequently used features | Start with Dashboard, Dashboard Editor and useful widgets, then bring the remaining P1 workflows to Stage 3. |
| C · Broad functional coverage | Bring P2 and P3 to at least Stage 2 and Stage 3 where appropriate. Group related providers and GUI families. |
| D · Daily usage feedback | Once the user begins using GPUI regularly, prioritize observed defects and usability feedback. Record its effect on the schedule. |
| E · Complete parity | Complete secondary flows, advanced controls and configuration, companion windows, deferred native interactions, Clipboard History, Radial Menu and all other preserved criteria. |
| F · Final acceptance | Complete the original functional, native, accessibility, performance, compatibility, regression, lifecycle and delivery gates. |

Keep advanced companion windows in the later full-parity pass. Ordinary primary-tool floating and native transitions belong in Pass A.

When a workflow meets its current-pass target, record the functionality, gaps, verification, deferred work and safety issues, then continue the next highest applicable priority. Focused tests and essential native smoke are required for Stage 3. Keep data integrity, checked persistence, cancellation, error handling, worker lifetimes and critical native safeguards with the work that needs them.

At the November 26 shift to Pass A, begin with owner-bound App Editor Browse against the existing Add/Edit draft. Follow with canonical Folder and Bookmark authoring, then native Explorer drop. This order lets drop reuse the real draft and store owners. Omni Search can then admit checked application, folder and bookmark sources while Notes, Todo and Calendar availability is tracked explicitly. Preserve G01 hardware and virtual-desktop evidence as an open P0 requirement during independent source work. [Readiness and evidence](DAILY_DRIVER_READINESS.md#current-readiness)

## Functional implementation

Inspect the relevant egui implementation and map its real controls, modes, state, actions, and effects. Implement usable GPUI workflows using the authoritative engine, commands, canonical data, and persistence. Each shipped increment must exercise its actual feature. Count empty shells, mock data, and nonfunctional controls as unfinished.

Write meaningful tests alongside the implementation. Use scoped `cargo check --locked --profile fast-dev --bin multi_launcher` and include affected library or test targets when appropriate. Check meaningful test code before the linked batch when practical. Use these checks for types, ownership, API and integration issues. Obtain independent source review and resolve blocking architecture, safety, and compatibility issues during the increment. Record tests as written, type-checked, or executed according to the actual evidence.

Apply the source ownership rules above and keep small coherent checkpoint commits. Safe independent implementation can proceed with explicit verification gaps. Maintain separate functional and acceptance status for every GUI.

## Grouped verification, refinement and acceptance

Before an expensive link, identify the affected Cargo packages and targets. Use scoped locked application, library and test-target checks where practical. Inspect test-only imports, feature gates, macros and fixture setup. Verify the intended selectors from the test inventory and confirm the run selects a nonzero intended set. Compile only affected test targets. Continue using Nextest and the repository runner configuration.

Combine focused Nextest selectors by affected package and target. Reuse linked binaries for additional selectors and failed-test retries while the relevant source, dependencies, build configuration and fixtures still apply. Count results only for the source those binaries cover. Record compilation, linking, and execution costs separately where evidence distinguishes them. Some focused links have taken 20–30 minutes while tests run in seconds. Favor meaningful implementation between those builds and preserve compiler flags, profiles, features, toolchain, environment, target directory, and caches unless the work needs a change. Full-suite testing and release builds require a concrete scope, risk, or existing acceptance gate.

While a long compile or link is active, use the Planner, Reviewer and parent for independent read-only discovery, next-batch planning, review of committed source, and reusable component discovery. Prepare owned fixtures, native scenarios, selectors and relevant records. Keep source inputs to the active build stable and reserve the target directory for one expensive Cargo process at a time.

Where practical, build one native Windows application candidate for the batch and exercise the related workflows in egui and GPUI using that same artifact. Compare behavior and appearance against recorded baseline outcomes. Collect related failures before building a correction if that is safe and leaves the cause clear. Combine related fixes and cosmetic adjustments into scoped correction cycles and revalidate the affected behavior. Verify each batch before allowing excessive unverified implementation to accumulate. Formally accept only the criteria whose required evidence has passed.

Parameterize recurring Windows scenarios by GUI, typed entry route, fixture and expected effects. Reuse the steps for Search open, keyboard and pointer activation, Dock and Pop Out, saved geometry, pinning, focus and foreground transfer, Escape and Close, Jump Mode, clipboard interaction, persistence, cancellation and hidden-root behavior. Exercise applicable scenarios across related workspaces with the same candidate. Keep automated state and engine results separate from Windows interaction evidence. When desktop access is unavailable, continue eligible work and keep a bounded replay queue with the next native batch and outstanding risks visible in the checkpoint records.

## Verify high-risk changes at the affected boundary

Use immediate narrow verification for startup, shutdown, shared engine or service ownership, configuration writes or data loss, destructive operations, native window identity and foreground authority, global hotkeys and input routing, synchronization, cancellation, threading and retirement, unsafe Rust and Windows FFI, resource lifetimes, architecture used by dependent work, and regressions that stop meaningful testing. Resolve ordinary compilation failures promptly. Use grouped linking for independent lower-risk presentation work. Apply the narrowest useful check to each risk based on judgment and evidence.

## Preserve visual and functional verification

Use physical **1516 × 937 pixels** at matched display scaling and equivalent application state for primary egui and GPUI behavior comparisons and screenshots. Inspect the stock egui layout. Preserve the GPUI query field at the top center during resize, scrolling and changes in result count. Use the background below Search for results or the empty-query dashboard. Give attached floating tools an independent window layer and scrolling content. Preserve query focus, navigation, autocomplete, and Jump Mode. Compare information density, control placement, spacing, alignment, and available workspace. Compact and minimum-size checks are supplemental. Apply the comparison baseline through fixtures and preserve default size, supported minimum, and saved geometry.

Use disposable owned native test profiles with Paste Sequences' Next and Cancel shortcuts unset before app construction. Keep production configuration semantics. Record native scenarios separately from headless or shared-engine tests. Continue eligible implementation if native access is temporarily unavailable and keep the affected verification and acceptance open.

## Investigate build performance at an existing checkpoint

Start with existing receipts and Cargo timing reports. Capture timings on the next already-required representative build where practical. Inspect the effective compiler and linker settings, shared-crate compilation and code generation, debug information and link time, CPU use, peak memory and paging, parallelism, incremental behavior, target storage and expensive dependency or crate boundaries. Distinguish measured costs from unknowns, including when Cargo reports an aggregate compiler invocation without separating linking.

Use that evidence to assess the current `fast-dev` profile, debug information level, Windows linker, job count, incremental compilation, compiler caching and selective crate extraction. Keep this investigation bounded to the migration checkpoint. Preserve the existing configuration and cache while evaluating options. If an option has a credible measurable benefit, compare one controlled change at a time using representative incremental work and retain the established configuration as a fallback. Adopt an adjustment only when the evidence shows a meaningful gain while preserving behavior, debugging, compatibility and verification. A broad build redesign or workspace restructure requires a concrete reason beyond speculative speedup.

The combined Folder Size report-effects test build took 1,500.2 s, with 815 fresh units and three dirty units. The shared-library test unit took 1,498.8 s, the regular library unit took 1,186.2 s with 861.2 s attributed to the compiler frontend, and the launcher test unit took 144.8 s. These units overlapped with two jobs on the eight-logical-CPU Windows MSVC host. The subsequent File Lock host build reused 816 units and compiled only the launcher test unit in 22.6 s, with 24.0 s elapsed. The cache resides on fixed NTFS storage. `fast-dev` inherits `dev`, uses line tables for workspace code and disables debug information for dependencies. Those Cargo reports give aggregate test-unit time. [Folder Size effects](CHECKPOINTS.md#g10-checked-folder-size-report-actions) · [File Lock host](CHECKPOINTS.md#g10-remembered-file-lock-dock-and-pop-out)

The required File Lock report-effects build took 656.3 s with the same 815 fresh and three dirty units. The library test unit took 655.0 s, the regular library took 383.4 s with 308.1 s attributed to code generation, and the launcher test unit took 27.9 s. Process samples observed `link.exe`, including one 24 s observation window, a 3,286 MiB peak linker working set and a 10,439 MiB peak single-compiler working set. The longest sampled compiler interval averaged 0.46 logical cores. Early system samples showed 20,594–20,716 MiB available memory, zero pages written per second and variable disk latency and page input. These samples do not attribute I/O or paging to a specific compiler or establish total standalone linker time. The three differing builds support the existing shared-library batching and warm-cache policy. A linker, storage or job-count change needs a controlled measurement before adoption. [File Lock report effects](CHECKPOINTS.md#g10-checked-file-lock-snapshot-and-executable-actions)

## Record progress and coordinate ownership

Keep the existing goal, checkpoint, validation, and parity documents current at meaningful boundaries. Distinguish specified, implemented, compilation checked, awaiting grouped verification, automated tests passed, native verification passed, formally accepted, and blocked or deferred. Record the GUI surfaces and working flows delivered, shared infrastructure reused or introduced, expensive shared-library build and launcher-only build counts, corrective builds, compile and link time, test execution time, outstanding native replay and opportunities for the next batch. Keep evidence once in the canonical receipt and link to it. Use the measurements to improve verified functional throughput. Track implementation breadth separately from accepted GUI counts.

Review coherent batches and verify high-risk boundaries immediately. Assess ownership, behavior, safety and regression risk, and distinguish blocking fixes from work for grouped refinement. Reuse earlier discovery and verified evidence. Record each assignment’s role, model and effort, accepted capability or milestone outcome, material rework, and any escalation in the existing checkpoint. Compare accepted outcomes per measured percentage point of weekly allowance, and track escalation frequency across checkpoints. Record usage as unavailable when there is no receipt. Use elapsed build and verification times as diagnostic context. Continue resolving foundational defects and delivering related GUI families until the original parity goal is complete or every remaining path has a genuine recorded blocker. Keep testing throughout implementation and require the original functional, safety and final acceptance evidence.
