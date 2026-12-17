# GPUI migration execution strategy

[EXECUTION.md](EXECUTION.md) governs operations, including [startup and recovery](EXECUTION.md#mandatory-startup-and-resumption). This reference supports decisions about assignment, implementation, infrastructure and verification. Consult applicable sections as needed. Preserve the [master goal](../../CODEX_GOAL_GPUI_UI_PARITY.md), [egui replication](EXECUTION_DIRECTIVE.md), [Windowing](DAILY_DRIVER_WINDOWING.md), [visual parity](VISUAL_PARITY.md) and [validation](VALIDATION_STRATEGY.md) requirements.

## Continue the existing migration

Follow [STATUS.md](STATUS.md) and [user priorities](USER_PRIORITIES.md) on the current branch. Consult affected [plugin maturity](PLUGIN_MATURITY_REGISTER.md) and [daily-driver readiness](DAILY_DRIVER_READINESS.md) criteria alongside the relevant matrix rows. Keep a single authoritative engine and complete egui fallback.

## Balanced agent allocation

Use the configured roles for work that advances an approved package. Keep the named owner through diagnosis, corrections and verification handoff. Confirm results from actual assignments. Never create an assignment solely to reconfirm a role or repeat a completed investigation.

The project configuration and available runtime roles support the following routes. Preserve the default service tier and High reasoning in explicit Plan mode. Distinguish configured defaults from effective settings the client exposes. Verify model identifiers, effort values, permissions and availability before changing any definition.

| Role | Model | Reasoning | Assignment |
| --- | --- | --- | --- |
| Orchestrator and unnamed defaults | `gpt-6.2-sol` | Low | Coordinate priority, ownership, resources, native verification, acceptance and Git |
| `planner` | `gpt-6.2-sol` | Low | Resolve new architectural decisions, dependencies or ambiguous handoffs |
| `implementer` | `gpt-6-luna` | Max | Implement nontrivial, well-defined milestones |
| `complex_implementer` | `gpt-6.3-astra` | Medium | Own bounded cross-component, architectural, shared-infrastructure or high-risk implementation |
| `explorer` | `gpt-6-luna` | High | Read-only discovery, routine diagnostic and evidence analysis, focused selector and fixture recommendations |
| `bulk_implementer` | `gpt-6-luna` | High | Established patterns, focused regression fixes, documentation drafts and verification preparation |
| `escalation_implementer` | `gpt-6.3-astra` | High | Diagnose difficult ownership, persistence or native lifecycle failures using prior evidence |
| `reviewer` | `gpt-6.2-sol` | Low | Review bounded, stable diffs and acceptance evidence |

Use Luna for suitable routine work. Route structural GPUI, shared lifecycle, focus and input authority, MkMacro control flow, command bus or cross-component changes directly to Astra Medium. Return compiler errors and failed tests to the accountable owner with the smallest useful diagnostic excerpt. Escalate difficult blockers with prior diagnostics, failed approaches and a new hypothesis. Repeating the same attempt requires new evidence or a justified bounded increase in supported reasoning.

The existing seven named roles cover documentation and verification preparation. A read-only explorer can analyze relevant evidence and propose checks. A bulk implementer can prepare records or fixtures under explicit ownership. Dedicated roles would duplicate these assignments. Keep existing definitions and retained context unless a concrete capability gap warrants a supported change.

Apply [source and resource ownership](EXECUTION.md#order-and-ownership). Serialize work on the same domain owner, persistence contract, runtime, host lifecycle or shared files, including the root frontend, Cargo configuration and canonical records. Independent preparation must have stable inputs and deterministic integration.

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

The coordinator groups related corrections under the [user priority order](USER_PRIORITIES.md) and [package policy](EXECUTION.md#order-and-ownership). Reuse existing source references, tests and receipts. Split when boundaries, dependencies, verification risk or link cost require it. Preserve G00–G26 ownership and record dependency-driven departures.

Examples include structured text with JSON, XML, and Regex. Clipboard History, Clipboard Modify, and Clipboard Snippets share clipboard workflows. File Search, Folder Size, File Locks, Duplicate Finder, and ZIP utilities share file operations. Diff, Batch Rename, and Search & Replace can share preview and apply controls. Notes and Markdown Studio share document workflows. Calculation Pad, converters, and table tools share input and data presentation. Dashboard and organizer widgets, screenshot and native overlays, and Automation, MkMacro, Radial Menu, and related authoring interfaces offer further families. Choose concrete batches from the source and documented dependencies.

## Schedule around compilation boundaries

Recent shared-library and launcher test builds have taken 12–30 minutes. Warm launcher-only test builds can take about 15–30 seconds. Use the actual affected packages and targets to order several related checkpoints where practical. Identify their shared-engine needs together, consolidate related library changes, and establish stable interfaces before multiple frontend consumers depend on them. Check those interfaces during development and verify high-risk shared boundaries before substantial dependent implementation. Keep frontend-only work within frontend targets when the existing ownership fits. Preserve one authoritative implementation and choose the architectural boundary on its merits.

Keep small, coherent commits. Related lower-risk increments may be compilation-checked and committed before one grouped linked verification run. Aim for two to five related increments between expensive shared-library builds when their dependencies, risk, complexity and verification backlog allow it. Run inexpensive launcher-only tests more frequently when they provide useful evidence. Apply the immediate verification requirements below at high-risk boundaries and record the outstanding checks for each unverified commit.

## Migration passes

| Pass | Objective |
| --- | --- |
| A · Daily-driver implementation | Bring P0 to Stage 3 or higher. Deliver applicable primary-tool floating and supported native transitions alongside ordinary workflows, including concurrent tools. |
| B · Dashboard and frequently used features | Start with Dashboard, Dashboard Editor and useful widgets, then bring the remaining P1 workflows to Stage 3. |
| C · Broad functional coverage | Bring P2 and P3 to at least Stage 2 and Stage 3 where appropriate. Group related providers and GUI families. |
| D · Daily usage feedback | Once the user begins using GPUI regularly, prioritize observed defects and usability feedback. Record its effect on the schedule. |
| E · Complete parity | Complete secondary flows, advanced controls and configuration, companion windows, deferred native interactions, Clipboard History, Radial Menu and all other preserved criteria. |
| F · Final acceptance | Complete the original functional, native, accessibility, performance, compatibility, regression, lifecycle and delivery gates. |

Keep advanced companion windows in the later full-parity pass. Ordinary primary-tool floating and native transitions belong in Pass A.

When a workflow meets its current-pass target, record the functionality, gaps, verification, deferred work and safety issues, then continue the next highest applicable priority. Focused tests and essential native smoke are required for Stage 3. Keep data integrity, checked persistence, cancellation, error handling, worker lifetimes and critical native safeguards with the work that needs them.

The November 26 Pass A sequence used App Editor Browse, canonical Folder and Bookmark authoring, then native Explorer drop so later consumers could reuse checked owners. Use [STATUS.md](STATUS.md) for current work. Preserve outstanding G01 hardware and virtual-desktop evidence as open P0 requirements during independent implementation. [Readiness and evidence](DAILY_DRIVER_READINESS.md#current-readiness)

## Functional implementation

Inspect the relevant egui implementation and map its real controls, modes, state, actions, and effects. Implement usable GPUI workflows using the authoritative engine, commands, canonical data, and persistence. Each shipped increment must exercise its actual feature. Count empty shells, mock data, and nonfunctional controls as unfinished.

Write meaningful tests alongside the implementation. Use scoped `cargo check --locked --profile fast-dev --bin multi_launcher` and include affected library or test targets when appropriate. Check meaningful test code before the linked batch when practical. Use these checks for types, ownership, API and integration issues. Obtain independent review at the coherent checkpoint and earlier at affected high-risk or required boundaries. Resolve blocking architecture, safety and compatibility issues before dependent work. Record tests as written, type-checked, or executed according to the actual evidence.

Apply the source ownership rules above and keep small coherent checkpoint commits. Safe independent implementation can proceed with explicit verification gaps. Maintain separate functional and acceptance status for every GUI.

## Grouped verification, refinement and acceptance

Before an expensive link, identify the affected Cargo packages and targets. Use scoped locked application, library and test-target checks where practical. Inspect test-only imports, feature gates, macros and fixture setup. Verify the intended selectors from the test inventory and confirm the run selects a nonzero intended set. Compile only affected test targets. Continue using Nextest and the repository runner configuration.

Combine focused Nextest selectors by affected package and target. Reuse linked binaries for additional selectors and failed-test retries while the relevant source, dependencies, build configuration and fixtures still apply. Count results only for the source those binaries cover. Record compilation, linking, and execution costs separately where evidence distinguishes them. Some focused links have taken 20–30 minutes while tests run in seconds. Favor meaningful implementation between those builds and preserve compiler flags, profiles, features, toolchain, environment, target directory, and caches unless the work needs a change. Full-suite testing and release builds require a concrete scope, risk, or existing acceptance gate.

During a long compile or link, preserve its source inputs and the single heavy Cargo slot. Use retained workers for independent fixture, selector, evidence or documentation preparation when it serves the package. Use completion notifications instead of repeated polling. Wait when there is no useful independent work.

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

Record delivered workflows, outstanding replay, applicable evidence, material rework and escalation under the [documentation protocol](DOCUMENTATION_PROTOCOL.md). Keep compilation, test execution, native verification, visual comparison, formal acceptance and blocked criteria distinct. Use measured build counts, corrective links and timings where available to adjust batching. Follow [efficiency measurement](EXECUTION.md#efficiency-measurement).

**Policy review observation.** Two account-wide seven-day samples moved from 43% to 44% within the same reset window. The available account view supplied no per-role breakdown. These values cannot attribute the change to this migration, any model or a checkpoint. The user’s approximate 54% orchestrator observation remains unverified by those samples.
