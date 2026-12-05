# Supplemental Directive — Screenshot-Guided GPUI Structural and Visual Parity

The [Execution Directive](EXECUTION_DIRECTIVE.md) governs exact egui replication, context menus, sequencing and acceptance. Any earlier flexibility below is superseded by that directive.

Continue the existing `feat/gpui-ui-parity` migration and preserve all previously established goals, user priorities, windowing requirements, balanced agent configuration, and compilation-aware execution policies.

This directive clarifies the visual and structural expectations for the GPUI migration based on my actual usage of the current implementation.

## 1. User feedback

The GPUI implementation is progressing well functionally, but several interfaces look and feel substantially different from their existing egui counterparts.

GPUI replaces the frontend technology. It should reproduce the appearance, organization and behavior of the existing Multi Launcher interface as closely as technically achievable.

The existing egui UI should remain the authoritative reference for the placement, organization, grouping, information density, and ordinary interaction of each plugin interface.

Preserve the benefits of GPUI and GPUI Kit while retaining the recognizable layout of the existing application.

## 2. Introduce screenshot-guided implementation

For each applicable plugin GUI, use actual screenshots of the existing egui application as a visual reference.

Before implementing a new GPUI GUI or performing a substantial layout reconciliation:

1. Inspect the existing egui source and relevant GUI specification.
2. Open the actual egui application and navigate to the relevant plugin.
3. Populate representative synthetic or disposable test data.
4. Capture the actual interface.
5. Record the screenshot and its relevant environment and application state.
6. Use that screenshot and the source-backed behavior as the reference for the GPUI implementation.

For already implemented GPUI interfaces, capture the equivalent current GPUI presentation and identify meaningful differences.

Do not rely solely on descriptions of the egui source, inferred layouts, generated mockups, or the default arrangement of GPUI Kit components.

If live desktop capture is unavailable, record the limitation and continue eligible source-based work. Do not fabricate screenshot evidence or claim visual acceptance.

## 3. Preserve structural layout

Preserve the established egui organization on every applicable workflow.

This includes:

- Button placement and ordering.
- Horizontal and vertical toolbar organization.
- Menu and tab organization.
- Primary and secondary action grouping.
- Side-by-side and stacked editor relationships.
- Input, output, preview and result panel relationships.
- Footer actions such as Save, Apply, Cancel, Copy and Close.
- Section ordering and visual hierarchy.
- Default window proportions.
- Useful information density.
- Independent scrolling regions.
- Appropriate splitters, resizing behavior, collapse controls and compact layouts.
- Familiar keyboard navigation and focus order.

Do not automatically transform compact egui toolbars into large vertically stacked GPUI controls.

Do not reorganize a multi-pane editor into a single scrolling form merely because that is easier to implement.

Do not relocate familiar actions to substantially different regions without an identifiable usability or technical reason.

Preserve intentional embedded, floating attached, native Pop Out/Dock, and modal presentations according to the existing windowing contract.

## 4. Visual appearance

Use shared components and semantic theme mapping where they reproduce the egui reference. Use custom GPUI composition where framework defaults differ materially. Match typography, colors, borders, icons, hover, disabled and focus states, spacing, density, and configured preferences. Correct meaningful discrepancies and keep unavoidable differences open under the [Execution Directive](EXECUTION_DIRECTIVE.md#replicate-egui).

## 5. Persist actual screenshot references

Use the existing GPUI planning and evidence directory.

Store the authoritative visual-parity methodology in:

`docs/plans/gpui-ui-parity/VISUAL_PARITY.md`

Store curated actual screenshots under:

`docs/plans/gpui-ui-parity/evidence/visual/<gui-id>/`

Use separate `egui/` and `gpui/` subdirectories with consistent scenario names.

Record relevant provenance in a concise evidence README or existing evidence record:

- Stable GUI ID.
- Source commit and application artifact identity.
- Screenshot capture date.
- Frontend.
- Exact plugin entry route.
- Representative fixture and application state.
- Measured window dimensions.
- Display scaling and theme.
- Attached or native presentation.
- Significant intentional differences and outstanding issues.

Use the existing `gui/<id>.md` records to link to the applicable visual evidence.

Do not create a competing implementation ledger.

Commit only useful representative screenshots. Do not commit private application data, sensitive clipboard contents, real personal notes, credentials, excessive duplicate captures, or uncontrolled desktop recordings.

Confirm the saved image shows the intended test window before staging it. Some Windows capture responses include a full-display image even when the request targets one window. Check the actual image dimensions and visible content. Where the controller cannot return an owned window image, retain the verified behavior in the evidence record.

Short recordings may supplement screenshots when an interaction or animation cannot adequately be represented by static captures.

## 6. Timing and maturity requirements

Adopt this directive immediately at the next coherent checkpoint.

Before advancing from the Notes family, compare actual egui and GPUI Quick Notes and Note Editor states, including representative Details, Links, Aliases, Backlinks and editor workflows. Use equivalent disposable fixtures, configuration, window dimensions, DPI and themes. Compare control placement and dimensions, spacing, color, typography, density, menus, context menus, scrolling, and window behavior. Exercise right-click menus, keyboard navigation, editing, resizing, and Pop Out or Undock and Dock with actual Windows input. Correct meaningful differences in a grouped build and replay. Follow this cycle for each later family at its coherent checkpoint so the visual queue stays bounded.

When capture or input fails, diagnose the affected controller operation separately and retry with an owned fixture. Keep the affected visual acceptance open if useful observation cannot be restored, and continue independently actionable implementation. Reuse applicable native evidence and selectively reverify important earlier behavior with the corrected Windows launcher runner in the relevant grouped checkpoint.

Do not restart completed implementation or interrupt an unsafe in-progress native transition.

First address known launcher startup and render-stack regressions and complete the necessary shared infrastructure work.

For future GUI migrations, capture the existing egui interface before implementing its GPUI presentation wherever desktop access permits.

For existing GPUI daily-driver tools, perform targeted screenshot-guided layout reconciliation as part of bringing them from Stage 2 to Stage 3.

Do not wait until all lower-priority plugins are implemented before correcting major structural differences in the P0 tools.

Stage 3 daily-driver functionality must include:

- Sufficient ordinary-use functional parity.
- Applicable floating and native window behavior.
- Familiar structural organization and control placement.
- Appropriate information density and window proportions.
- Essential native interaction evidence.
- Representative actual visual comparison.

Stage 4 and Stage 5 retain broader secondary functionality, detailed cosmetic refinement, comprehensive visual acceptance and all original full-parity criteria.

Do not require exhaustive pixel-level matching before advancing beyond Stage 3.

## 7. Prioritize the current daily-driver set

Apply the visual reconciliation first to the established P0 and immediately relevant P1 interfaces.

Use the persisted user priorities as the controlling feature order.

Give particular attention to:

- Main Launcher and Search.
- Clipboard Modify.
- Clipboard Snippets.
- Notes and Quick Notes.
- Calculation Pad.
- MultiManager.
- Settings.
- App, Folder and Bookmark authoring.
- Temporary Files.
- Timers and Alarms.
- Ordinary Mouse Gestures.
- Dashboard and Dashboard Editor.

Preserve the current floating-window and state-preserving native rehosting implementations.

Complete the ordinary-use experience of these tools before spending substantial effort on exhaustive visual refinement of lower-priority plugins.

## 8. Batch screenshot capture and implementation

Preserve the compilation-aware execution strategy.

Do not perform an expensive application rebuild separately for every plugin or minor appearance adjustment.

Where practical:

1. Build or identify one coherent application candidate containing both frontends.
2. Open the applicable egui tools in sequence and capture the reference states.
3. Open the corresponding GPUI tools and capture their current states.
4. Identify a coherent batch of meaningful layout differences.
5. Assign bounded implementation packages.
6. Integrate related visual corrections.
7. Build one corrected candidate.
8. Capture and verify the affected tools again.

Use the established 1516 × 937 physical-pixel launcher comparison baseline at matched scaling and equivalent application state.

Supplement it with comparable tool-window dimensions and compact or minimum-size checks where relevant.

Reuse valid reference screenshots and previous verification evidence.

Do not introduce an exhaustive automated screenshot-diff framework unless a demonstrated technical need warrants it.

One agent owns the live desktop at a time. Follow the current balanced agent execution strategy for genuinely independent implementation assignments.

## 9. Agent responsibilities

The Planner identifies the visual reference, structural differences, affected source files, and bounded acceptance criteria.

The Implementer preserves existing functionality while correcting the applicable GPUI presentation.

The Reviewer compares the actual corrected GPUI capture against the egui reference where available.

Review control organization, sizing, density, accessibility, keyboard behavior, window ownership and preservation of working operations.

Distinguish meaningful structural differences from harmless framework-specific rendering differences.

Use focused reviews, not repeated exhaustive repository-wide investigations.

## 10. Preserve the existing implementation

Do not rewrite the shared application engine merely to improve visual similarity.

Preserve:

- Canonical persistence and shared domain operations.
- Retained application and editor sessions.
- Checked command and operation ownership.
- Native window lifecycle.
- Floating-window and Dock/Undock behavior.
- Existing editor-state transfer mechanisms.
- Keyboard and numpad navigation.
- Clipboard and global hotkey behavior.
- Existing configuration and egui compatibility.

Fix shared visual components at their appropriate architectural owner when multiple tools exhibit the same problem.

Avoid bespoke per-plugin workarounds when an existing reusable layout component can solve the discrepancy.

## 11. Persist and reconcile this directive

Save the complete supplemental directive in:

`docs/plans/gpui-ui-parity/VISUAL_PARITY.md`

Make concise linked updates to:

- `docs/CODEX_GOAL_GPUI_UI_PARITY.md`
- `docs/CODEX_KICKSTART_GPUI_UI_PARITY.md`
- `docs/plans/gpui-ui-parity/DESIGN_SYSTEM.md`
- `docs/plans/gpui-ui-parity/USER_PRIORITIES.md`
- `docs/plans/gpui-ui-parity/EXECUTION_STRATEGY.md`
- `docs/plans/gpui-ui-parity/DAILY_DRIVER_READINESS.md`
- `docs/plans/gpui-ui-parity/VALIDATION_STRATEGY.md`
- Relevant GUI specification and evidence records.

Require future agents to read the visual-parity directive through the existing mandatory startup and resumption sequence.

Preserve one authoritative source for the detailed requirements and reference it elsewhere.

Update existing maturity definitions and readiness criteria to distinguish ordinary structural and visual parity from exhaustive final visual polish.

Do not count documentation changes or screenshot collection alone as implemented functionality.

## 12. Continue the existing goal

Resume the latest coherent implementation checkpoint.

Do not restart the migration, create another branch, change the agent configuration, or abandon the breadth-first strategy.

Complete the remaining essential daily-driver functionality and applicable windowing behavior while introducing screenshot-guided structural parity.

The immediate objective is a GPUI frontend that I can actually daily-drive and that looks, feels and behaves sufficiently like the existing egui version.

Continue the remaining original GPUI parity program after that intermediate objective has been satisfied.
