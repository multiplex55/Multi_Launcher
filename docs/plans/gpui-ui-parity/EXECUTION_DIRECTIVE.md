# GPUI parity execution directive

This directive governs egui replication and the evidence required on the existing GPUI migration branch. It supersedes earlier latitude to redesign, reinterpret, simplify or reorganize the egui presentation. The [Master Goal](../../CODEX_GOAL_GPUI_UI_PARITY.md), [goal register](GOAL_REGISTER.md), and [final acceptance contract](FINAL_ACCEPTANCE.md) retain original scope, ownership and acceptance. Preserve completed work, valid evidence and outstanding blockers.

## Startup and resumption

Apply [EXECUTION.md](EXECUTION.md) for all operational decisions, including [role-specific recovery](EXECUTION.md#mandatory-startup-and-resumption), priorities, delegation, resource limits and verification scheduling. These procedures preserve every replication, safety and acceptance requirement below.

## Replicate egui

The committed egui frontend is the reference for every GUI, plugin, companion, child, menu and supported mode. Reproduce layout, hierarchy, geometry, control placement and order, labels, grouping, toolbars, field proportions, table columns and alignment, tree and grid structure, density, spacing, typography, colors, icons, states, independent scrolling and resize behavior as faithfully as technically achievable. Include empty, loading, error and completed presentations. Use custom GPUI composition when required. Keep egui intact and reuse canonical engine operations, persistence and retained state.

Match click, double-click, hover, right-click, context menus, tooltips, focus and tab order, shortcuts and physical numpad navigation, selection modifiers, drag-and-drop, clipboard, confirmation, cancellation, undo/redo, filtering, sorting, defaults, validation, persistence and Save/Apply/Cancel/Close semantics. Preserve window relationships, simultaneous utility windows, Floating/Dock/Undock/Pop Out, foreground restoration and virtual desktop behavior under the [windowing contract](DAILY_DRIVER_WINDOWING.md).

For each applicable context menu, inventory its trigger surfaces, exact items, order, groups, separators, submenus, conditions, target and selection behavior, effects, focus and dismissal. Fix the reported Notes discrepancy early in the daily-driver pass, including menus in child surfaces and ordinary editor workflows. Reopen earlier maturity claims where evidence reveals gaps. For any technically unavoidable difference, investigate shared or custom GPUI composition first, record source references and affected criteria, and keep the requirement open pending explicit user acceptance.

## Execution order

Follow [EXECUTION.md](EXECUTION.md) for the current order and [STATUS.md](STATUS.md) for the active checkpoint. Advance whole GUI families toward Stage 4 using [user priorities](USER_PRIORITIES.md), then complete G25 and G26. Final acceptance retains frontend independence, canonical data round trips, selection and lifecycle, cross-plugin behavior, native Windows and accessibility, performance and resources, startup and shutdown, recovery, regression coverage and production packaging. Preserve egui as a supported selectable frontend and ordinary-launch default. Stage 5 requires original and updated acceptance evidence. GPUI must deliver all applicable functions through its own frontend.

## GUI comparison and evidence

For each affected GUI, inspect egui source, children, callbacks, menus, commands, settings and shared services. Run egui with disposable data and capture representative states, child dialogs, dropdowns, menus, alternate modes and key interactions. Use the established 1516 × 937 physical-pixel comparison where applicable, matched DPI, theme, geometry and fixtures, and relevant compact and resized cases. Keep captures in the existing evidence structure. Implement against that reference with the shared engine. Capture equivalent GPUI states and compare visuals, every relevant action, navigation and window behavior, outcomes and persisted data. Correct material discrepancies. Carry forward still-applicable evidence and record any unavailable native check explicitly.

Finish the remaining Notes Details, Links, Aliases, Backlinks and applicable editor workflows. Before advancing from the Notes family, run the consolidated paired Windows reconciliation in [Visual Parity](VISUAL_PARITY.md#6-timing-and-maturity-requirements). Use the same capture, interaction and correction cycle for each later GUI family at its coherent checkpoint. Batch native captures, related changes and candidate builds. Investigate controller failures within a bounded diagnostic pass. Carry forward independently actionable work while keeping affected native and visual criteria open. Selectively rerun important earlier behavior with the corrected Windows test runner in the relevant grouped checkpoints.

Use scoped checks and targeted Nextest, grouped linked builds and native replay, with immediate checks for destructive effects, data integrity and high-risk platform changes. Keep Paste Sequence Next and Cancel hotkeys unset in disposable app fixtures before construction. Preserve responsiveness, cancellation and bounded render ownership. Record separately what is specified, implemented, focused-test verified, native verified, matched against egui and formally accepted.

### Stable Windows test applications

Launch the same `target/fast-dev/multi_launcher.exe` with `--ui=egui` or `--ui=gpui`. Give each run its own disposable working directory with matched settings and synthetic files. Record the SHA-256 and actual Computer Use application ID. Confirm the published application identity through normal Computer Use approval flows and record recurring prompts. Leave global permission settings alone.

Use `target/fast-dev/multi_launcher_test_fixture.exe` for synthetic windows. Build it with `cargo build --locked --profile fast-dev --bin multi_launcher_test_fixture` when its source changes. Repeat `--window "TITLE" X Y WIDTH HEIGHT` for multiple standard windows in one process, or launch additional instances of the same executable. Titles identify owned targets and geometry specifies Windows outer bounds. Add fixture capabilities as concrete replays require them. Check the exact executable identity and target titles before interaction, close the owned windows after the run, and verify fixture files. Preserve actual native interaction and paired captures.

## Checkpoints and continuation

Follow the [checkpoint and continuation policy](EXECUTION.md#verification-and-checkpoints) and [documentation protocol](DOCUMENTATION_PROTOCOL.md). Completion requires full original acceptance and the egui criteria here.
