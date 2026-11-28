# Daily-driver windowing and workspace parity

**User clarification date:** 2026-11-28  
**Applies to:** the existing Multi Launcher GPUI parity migration on `feat/gpui-ui-parity`  
**Authority:** user-directed clarification of ordinary UI behavior, implementation priority, and daily-driver readiness  
**Status:** active requirement; implementation and acceptance status belong in the existing progress, readiness, GUI, and evidence records

Continue the existing Multi Launcher GPUI migration on its current goal branch.

I have tried the current GPUI implementation and want to clarify the intended user experience and the requirements for calling it daily-driveable. Use the existing egui implementation as the authoritative behavioral reference. Derive the details from its source and actual runtime behavior; this directive does not depend on supplied screenshots.

The immediate objective is to bring the established daily-driver set of plugins to sufficient practical parity with egui, including the window behavior that makes those plugins useful together.

**Do not call the GPUI frontend daily-driveable until its applicable daily-driver tools support the required internal floating windows and native Undock/Dock behavior.**

## 1. What “floating,” “docked,” and “undocked” mean

Use these definitions consistently throughout implementation and acceptance:

**Docked / attached inside the launcher**

A tool appears as its own movable, resizable, nonmodal window within the main launcher workspace. It has a meaningful title, a distinct title bar, appropriate window controls, its own content area, and independent geometry and focus.

Several such windows can remain open together. They can overlap, change their front-to-back order, and be arranged independently.

A docked tool must not become a full-width section appended to the main vertical layout beneath Search when its egui counterpart is an internal floating window.

**Undocked / popped out**

The same tool session appears in a separate native Windows window. Its native placement, ownership, focus, visibility, and close behavior must follow the established egui behavior.

**Docking again**

The existing tool session returns to a movable, resizable internal window in the launcher. Preserve its working state and restore appropriate internal geometry.

Treat this as a change of presentation for the existing session. Do not silently close the tool and reconstruct a fresh session.

These requirements apply to GUI surfaces that have corresponding window presentations in egui. Search-only providers and direct commands do not need invented windows.

## 2. Reuse the existing Hash hosting work

User observation on 2026-11-28: Hash Generator already supports native Undock and Dock, but its attached presentation returns it to inline content in the main layout rather than to its own floating window inside the launcher.

Reconcile this observation with the current implementation. Preserve subsequent fixes and verify any already completed behavior rather than rebuilding it.

Inspect and reuse Hash’s existing hosting, retained state, native ownership, and transition mechanisms. Correct the attached presentation so that Dock returns Hash to an internal movable, resizable window.

Use the other existing GPUI hosting implementations where they provide useful working mechanisms. Extend this foundation to the daily-driver tools while preserving their existing functionality and safeguards.

## 3. How the launcher should look and feel

The result should feel like the same desktop launcher and collection of utilities that the egui version provides, implemented with native GPUI and GPUI Kit.

### Main launcher

Keep the menu and query region at a stable position near the top, with the query field anchored top-center as already required by the migration goal.

Opening tools, changing results, scrolling tool content, dragging windows, and resizing windows must not move the query field or turn it into part of a particular plugin.

The launcher’s main background content should behave as follows:

- Empty query: show the configured dashboard when enabled.
- Nonempty query: show the corresponding search results.
- Clearing the query: restore the configured empty-query presentation.
- Open tool windows: retain their independent sessions throughout those changes.

Verify the existing dashboard visibility logic before changing it. Distinguish a visibility defect from missing dashboard widgets or incomplete layout coverage.

### Internal tool windows

Render attached tools in a separate window layer within the launcher workspace, with independent position, size, stacking order, and focus.

Each window should have:

- A recognizable title bar identifying the tool and, where useful, its document or item.
- An appropriate close control.
- Consistent Dock/Undock or Pop Out controls where supported.
- Visible resizing affordances and sensible minimum dimensions.
- Clear focused and unfocused states.
- Predictable click-to-front behavior.
- Its own scrolling content area where needed.
- Compact, organized toolbars that preserve the familiar egui control grouping.

Preserve collapse and other window actions where the baseline provides them. Choose sensible default placement and sizing, retain remembered geometry according to existing settings, and keep windows reachable after launcher resizing or display changes.

Implement the familiar egui window behavior without adding an unrelated tabbed workspace, snapping system, or IDE-style docking arrangement.

### Visual presentation

Preserve the recognizable organization, useful information density, and control hierarchy of egui.

Honor the configured theme and text sizing. For the familiar dark theme, retain dark surfaces, the established accent colors, readable text, restrained borders, and clear selection and focus feedback.

Use the available space deliberately. Tool editors should have comfortable default sizes, and action buttons should fit their purpose. Avoid automatically stretching every tool and control across the entire launcher.

The dashboard should read as a useful composition of widgets, with an organized grid and appropriate proportions. Establish the composition using the most useful supported widgets, then expand coverage according to the existing priorities.

Exact pixel reproduction is not required. Preserve the interaction, organization, density, and usability that make the egui version comfortable to use.

## 4. Preserve independent sessions and editing state

Multiple different plugins must remain open and usable at the same time.

For example, I should be able to keep Notes, Calculation Pad, and another utility open, arrange them independently, switch between them, and continue using the launcher query.

Preserve multiple independent instances where egui supports them. In particular, different notes should be able to remain open independently, while reopening the same note follows the baseline’s reuse behavior.

Opening, focusing, moving, resizing, docking, or closing one tool must not unexpectedly reset another.

Across permitted host transitions, preserve the applicable session state, including:

- Current document or item identity.
- Unsaved content and dirty status.
- Current mode, filters, and selected items.
- Caret, selection, scroll position, and supported undo behavior.
- Relevant pending work, results, and cancellation state.
- The correct owner for child dialogs and save/discard/cancel decisions.

Preserving only the draft string is insufficient if the rest of the editing session is silently lost.

Retain existing restrictions on transitions that are temporarily unsafe, such as particular pending operations or active input composition. Communicate those restrictions appropriately and preserve the session.

Keep focus and shortcuts scoped to their intended owners. Typing in a tool must not modify Search, and launcher navigation must not unexpectedly consume a tool’s editing keys. Escape should respect the active child, confirmation, tool, and launcher behavior established by egui.

## 5. What “sufficient daily-driver parity” means

The daily-driver milestone has two requirements:

1. The shared window behavior works across the applicable daily-driver GUI surfaces.
2. The established daily-driver workflows have sufficient ordinary-use parity with egui.

A demonstration involving only Hash and one editor establishes the hosting pattern. It does not establish daily-driver readiness for the whole frontend.

Use `docs/plans/gpui-ui-parity/USER_PRIORITIES.md` for the detailed priority order and inventory. Preserve the established daily-driver scope, including:

- Launcher search, Google/web search, application launching and ordinary application authoring.
- Folders, bookmarks, aliases, Explorer drag and drop, and Omni Search.
- Clipboard Modify and Clipboard Snippets.
- Notes and Calculation Pad.
- MultiManager.
- Temporary Files, Timers, and Alarms.
- Relevant Settings and persistence.
- Keyboard and numpad navigation, common Jump Mode, global invocation, foreground restoration, and virtual-desktop behavior.
- Mouse gestures at their established priority.
- Dashboard and Dashboard Editor soon after the core essentials, with the basic home presentation addressed alongside the launcher workspace.

For each daily-driver workflow, sufficient parity includes the common controls, normal input paths, configuration, persistence, error handling, cancellation, close behavior, and native integration needed for ordinary use.

Where the egui GUI is an internal floating window, the GPUI version must provide that presentation. Where egui supports native Pop Out/Dock, preserve that supported round trip.

Keep advanced secondary features and lower-priority plugins tracked under the existing full-parity goal. This milestone does not require exhaustive Stage 4/5 completion across the entire plugin catalogue.

At the same time, do not classify missing ordinary window behavior as optional visual polish.

## 6. Implementation sequence

At the next coherent checkpoint:

1. Finish and record the current bounded change.

2. Update the existing priorities, execution strategy, daily-driver readiness criteria, and affected GUI records to persist this clarification. Add concise references from the goal or kickstart where needed. Keep one consistent migration plan.

3. Inspect the actual egui window behavior and the current GPUI hosts. Create a compact working inventory of the applicable daily-driver tools: expected host modes, current presentation, important missing behavior, and verification status.

4. Establish the internal floating-window presentation using Hash’s existing native transition work and at least one stateful editor such as Notes. Include another representative daily-driver tool, such as Snippets or Calculation Pad, to verify concurrent use.

5. Apply the proven behavior to the remaining applicable daily-driver GUIs in related batches. Continue closing important ordinary-use gaps across the daily-driver set.

6. Improve the dashboard composition and useful widget coverage according to the existing priorities, while retaining the query/dashboard/results relationship defined above.

7. Produce and verify a coherent runnable candidate before declaring daily-driver readiness.

Use the existing shared engine, canonical data, typed commands, settings, and working plugin implementations. Keep any common hosting work focused on GPUI presentation and lifecycle responsibilities. Keep exactly one selected frontend active; a GPUI session must provide these interfaces through GPUI without an egui host or fallback window.

Retain the current branch and overall migration goal. Continue following the existing checkpoint, commit, push, and execution policies. Preserve one active source writer, one shared heavy Cargo process, and one native desktop controller; use bounded read-only delegation where it helps.

## 7. Required acceptance scenarios

Verify these scenarios against the actual application:

- Open Notes, Calculation Pad, and another tool together.
- Move, resize, overlap, and focus their internal windows independently.
- Continue editing and using each tool without closing the others.
- Enter and clear launcher queries while the tool sessions remain intact.
- Confirm the background switches appropriately between search results and the empty-query dashboard.
- Pop out a dirty editor, use it in its native window, and dock it back into an internal floating window.
- Verify preservation of the applicable document and editing state through that round trip.
- Open different notes independently, then reopen the same note and verify the correct reuse behavior.
- Close one tool without closing, resetting, or prompting on behalf of another.
- Verify the correct Save/Discard/Cancel behavior for the tool being closed.
- Exercise keyboard navigation, focus, and Escape across the launcher, tools, and child dialogs.
- Verify root hide/reveal, independent native utility behavior, virtual desktops, and reachable window geometry according to the egui baseline.
- Confirm window movement and host changes do not duplicate operations or unexpectedly restart or cancel work.

Apply the relevant checks across the daily-driver tools. A successful representative demonstration must be followed by sufficient coverage of the remaining applicable tools.

## 8. Verification and readiness reporting

Use the established 1516 × 937 comparison size with matched display scaling and equivalent application state. Inspect and run egui as the reference where native access is available. Generate comparison evidence as useful; no supplied screenshots are required.

Respect the existing batched-verification strategy and long build times:

- Group related implementation work.
- Use focused Nextest checks for affected behavior.
- Reuse coherent candidate builds for related native scenarios.
- Broaden verification only to resolve a concrete risk or satisfy an applicable gate.

Keep source inspection, automated tests, and observed native behavior distinct.

If native verification is blocked, record the exact remaining scenario and blocker, continue useful implementation, and leave the affected readiness criteria open.

Report progress separately for:

- Shared internal floating-window behavior.
- Native Undock/Dock and state preservation.
- Adoption across the daily-driver GUIs.
- Ordinary-use parity across the daily-driver workflows.
- Remaining native verification.

**Do not call GPUI daily-driveable while required daily-driver tools still use inline panels in place of their egui floating windows, while required Dock/Undock transitions lose state, or while essential native readiness checks remain unverified.**

Proceed with implementation and verification of this revised milestone. Once these requirements are satisfied, resume the remaining prioritized migration work through the established window behavior.
