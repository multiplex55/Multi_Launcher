# G17 — Diagram Studio and every child surface

**Status: not started.** All checkpoints below are not started. Execute on the initiative's single branch. egui remains the no-argument default; GPUI is an explicitly selected native frontend.

## Objective and dependencies

Recreate the complete Diagram Studio experience in GPUI Kit: Mermaid authoring and preview, native Visual documents, viewers, document transitions, properties, templates, and import/export interactions. Preserve the existing capabilities and supported syntax. Visual polish may change drawing and typography, but must not remove an editing operation, alter document meaning, or replace the studio with a preview-only screen.

Requires the applicable G00–G04 foundation gates and G05 common routes, utility hosts, actions, focus, dialogs, and resource ownership. Use [REQUIREMENTS](../REQUIREMENTS.md) and [VALIDATION_STRATEGY](../VALIDATION_STRATEGY.md). Reuse the shared text-editing and asset adapters established elsewhere; record a dependency if a required adapter is incomplete. Do not introduce a WebView to obtain Mermaid rendering.

## Source seeds and architectural ownership

Baseline: `multiplex55/Multi_Launcher` at `f7bc610a86bcad1c14b69dce65b1d804df1b7934`. Reconcile later source changes before implementation.

- [Studio UI](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/gui/diagram_studio.rs): menus, canvases, retained edits, hosts, child presentations, and existing behavior tests.
- [Document controller](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/diagram/document.rs) and [session](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/diagram/session.rs): document identities, dirty transitions, and history.
- [Visual canvas](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/diagram/visual_canvas.rs), [rendering](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/diagram/rendering.rs), and [Mermaid](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/diagram/mermaid.rs): preserve domain geometry, accepted syntax, and render semantics.

The existing diagram subsystem owns documents, conversions, persistence, export, and history. The GPUI adapter owns input dispatch, focus, textures, window lifecycle, and presentation. Extract UI-coupled state only when necessary; do not create a second diagram format or parallel editor engine.

## Per-GUI parity scope

Create separately tracked parity rows for Mermaid Source, Split, and viewer modes; Visual canvas; detached viewers; source assistance and Colors; properties sidebar; template interactions; save/discard/cancel prompts; import reports; and export destinations/warnings. Follow every child-opening call in the studio rather than treating the parent window as the full feature.

Preserve File/Edit/View/Templates/Help menus and the action strip; source restoration; resizable independently scrolling properties; tool and zoom controls; source selections and shortcuts; suggestion application; render-pending and error states. Preserve source text when parsing cannot represent it, and preserve the established distinction between conversion, copying, and editing the original.

For Visual documents include object creation, selection and multiselection, marquee, dragging, resizing, snapping, groups/layers where present, alignment/distribution, minimap, inline labels, connector creation and endpoint reassignment, connector properties, and clipboard/history operations. Reproduce interaction precedence: text focus must protect text from canvas shortcuts, Escape must cancel an owned gesture before closing, and a late pointer release must not mutate a replaced document.

## Checkpoints

### G17-A — Map documents, child hosts, and editing transactions

**Status: not started.** **Owner:** the G17 implementer, with document behavior owned by `src/diagram/`.

**Work:** inventory routes, modes, child windows, commands, formats, and transition prompts; capture representative egui evidence; identify which existing state can be reused without GUI types. Define adapters for document identity, pending work, and commit/cancel effects.

**Invariants:** no new file format; no silent source conversion; stale document generations cannot accept edits.

**Evidence:** source-to-parity rows, reference captures, and targeted existing controller tests.

**Done:** every reachable surface has an owner and the first GPUI host opens the existing document model without duplicating persistence.

### G17-B — Recreate Mermaid editing and document workflows

**Status: not started.** **Owner:** GPUI studio/source-view adapter.

**Work:** implement source, split, viewer, menus, suggestions, Colors, templates, file operations, progress, errors, and dirty-transition decisions. Connect current rendering jobs and bounded image resources. Preserve state across docking/pop-out and resizing.

**Invariants:** canceled operations retain the draft; old render results cannot overwrite newer source; merely rendering a frame causes no export or save.

**Evidence:** production-view tests for edits and transitions; source/export comparisons; native text/focus review.

**Done:** Mermaid workflows and every associated child surface are usable through GPUI without an egui fallback window.

### G17-C — Recreate Visual editing and viewers

**Status: not started.** **Owner:** GPUI canvas/properties adapters; existing visual operations remain authoritative.

**Work:** implement selection, transforms, connectors, text, styling, assets, layers/groups, history, clipboard, and viewers according to the inventory. Preserve separate scrolling and toolbar reachability at supported sizes.

**Invariants:** one committed gesture creates the existing logical transaction; canceled/discarded gestures commit nothing; preview and export reflect the same document.

**Evidence:** pointer and keyboard interaction tests, reference documents, native canvas review, and representative export checks.

**Done:** all Visual parity rows, including connector endpoint reassignment and inline text cancellation, meet their acceptance cases.

### G17-D — Close parity and preserve the fallback

**Status: not started.** **Owner:** G17 implementer; bounded independent review for document/gesture ownership.

**Work:** resolve residual child dialogs, errors, focus, performance, and saved-document compatibility; exercise egui after shared changes.

**Invariants:** egui still opens the same saved documents; GPUI never opens an egui child; preview work remains bounded.

**Evidence:** completed parity rows, scoped test results, native screenshots, and representative large-document observations.

**Done:** all mandatory rows are verified, defects resolved, and coherent checkpoint commits recorded.

## Focused validation and continuation

Existing tests to locate by exact name include `visual_owned_label_inline_edit_commit_reedit_cancel_and_stale`, `visual_clipboard_events_deduplicate_and_failed_cut_preserves_scene`, `diagram_studio_visual_canvas_pointer_drag_moves_selection_once_and_supports_undo_redo`, and `diagram_studio_visual_canvas_text_focus_blocks_pointer_transform`. Discover the current compiled targets before selecting nextest filters; migrate behavior coverage rather than copying egui mechanics. Add GPUI production-view cases only for newly changed boundaries.

This goal completes after source/visual modes, children, persistence, exports, and applicable native interaction evidence pass. A working canvas alone is insufficient. Update the execution ledger, commit accepted checkpoints, and continue to the next ready goal. Record genuine blockers with preserved work and an exact next action; do not declare omitted modes complete or run the full nextest suite after each widget.

## Layer commands checkpoint

Diagram layer Add, Back and Forward use the shared transaction and undo owner with exact current selection and layer revision. Dirty and drag guards reject stale mutation. Source review and focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diagram-layers-and-gesture-health-add)

## Manual connector routes checkpoint

Manual connector Add, Remove and Reset use the shared geometry and transaction owner. Exact selection, revision and route checks protect edits, including cubic and point limits, undo and persistence. Source review and focused verification passed after the import correction. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#manual-connector-routes-and-calculator-quick-tools)

## Connector point dragging checkpoint

Manual connector points use shared handles and geometry. Exact original route, camera, mount, selection and capture checks protect preview and fast release. A validated final preview commits one undoable transaction. Source review and focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#connector-point-dragging-and-terminal-omni-quick-tools)

## Connector endpoint reconnect checkpoint

Connector endpoint reconnect uses shared target hit testing and rotated anchors, frozen original route, camera, capture and selection, and preserves the route and opposite endpoint. Checked preview commits one undoable transaction. Source review and focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#connector-endpoint-reconnect-and-cold-omni-quick-tools)

## Resize and rotate checkpoint

Individual and multiselection resize and rotate use shared expanded-selection and pivot geometry, frozen capture and validated preview committing one undoable transaction. Source review and focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diagram-resize-and-rotate-and-designer-temporary-files)

## Mermaid Viewer hosting checkpoint

Mermaid Viewer supports native Pop Out and Dock with retained camera, frame and document. Exact parent and child mounts, exclusive host ownership, existing attached and native focus, staged dock focus and guarded retirement, geometry and quit protect the retained viewer. Parent rehosting remains restricted while the child is active. Source review and focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#mermaid-viewer-hosting-and-asynchronous-window-switch-quick-tools)

## Visual Viewer checkpoint

Visual Viewer projects the typed committed shared scene using the parent asset cache. Independent read-only Fit, zoom and pan capture retain the same-document camera, while exact host and revision checks and stale retirement protect the viewer. Source review and focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-viewer-and-asynchronous-file-search-quick-tools)

## Visual presets checkpoint

Visual presets include primitive filtering, stable selected ID, first-survivor selection, stock 150 square grid and default layer, using the shared undo, persistence and projection owner. Source review and focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-presets-and-listed-temporary-file-quick-tools)

## Visual canvas clipboard checkpoint

Visual canvas Select All, Copy, Cut, Paste and Delete use the shared selection, scene fragment and transaction owner. Exact document, mount, revision, selection, native foreground and focus checks protect the shortcuts. Cut writes before deletion, matching-text repeated Paste uses stock offsets, and a completed mutation uses the shared undo path. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-canvas-clipboard-and-terminal-process-switch-quick-tools)

## Visual alignment and distribution checkpoint

Visual alignment and distribution use shared expanded-group and rotated-bound geometry, current selection and revision checks and a single undoable transaction. Distribution requires three selection roots. Focused verification passed. Actual desktop, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-alignment-and-distribution-and-live-screenshot-pins-list)

## Visual minimap checkpoint

The Visual minimap uses an independent clipped camera without changing document dirtiness or undo history. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-minimaps-and-direct-gesture-associations)

## Diagram authoring templates

Save As binds exact mode, mount, source and dirty draft, including linked state and active pointer and IME ownership. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diagram-authoring-templates-and-gesture-clipboard-modify)

## Visual marquee selection

Marquee uses the clipped drag threshold and preserves the primary selection. It updates selection only. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-marquee-and-gesture-clipboard-undo)

## Inline visual labels

Primitive double-click opens a clipped inline text field. Enter commits, Escape cancels and Shift+Enter remains available for multiline input. Text editing and IME retain keyboard ownership. Connectors open Properties and minimap interaction takes priority over artwork. Commit checks the current mount, document revision, object and selection before a shared replacement transaction. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#inline-visual-labels-and-gesture-snippet-run)

## Visual Object picker

The picker exposes stable object selection for overlapping and off-screen artwork through the existing selection and Properties owners. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-object-picker-and-prompted-gesture-snippet-run)

## Visual frame membership

Frame assignment, reparenting and detachment stage the selected objects and use the existing SetParent and undo owners. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-frame-membership-and-gesture-window-search-switch)

## Visual containers and swimlanes

Standalone containers and horizontal and vertical swimlanes use the shared visual document owner. Native, visual and formal acceptance remain pending. Compact-height native reachability remains open. Focused verification passed. [Verification](../VALIDATION_LOG.md#standalone-frames-and-gesture-timestamp-copy)

## Lane orientation

Lane orientation is implemented. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#lane-orientation-and-gesture-ip-copy)

## Connector Properties endpoints

Connector Properties supports endpoint editing. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#connector-endpoints-and-gesture-clipboard-modify-open)

## Two-click connectors

Two-click connector authoring uses the canvas interaction owner. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#two-click-connectors-and-gesture-snippets-open)

## Visual SVG and PNG export

Visual SVG and PNG export uses the visual document export owner. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-export-and-gesture-note-open)

## Mermaid source export

Mermaid .mmd source export supports the source editor and export prompt. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-source-export-and-gesture-timer-startalarm-set)

## Rendered Mermaid export

Rendered Mermaid SVG and PNG export uses the exact accepted renderer. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#rendered-mermaid-export-and-gesture-calendar-open)

## Draw.io export review

Draw.io export supports review and publish. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#drawio-export-review-and-gesture-todo-edit-open)

## Draw.io reviewed import

Draw.io reviewed import/copy/Open guards exact bytes and cold rollback before effect. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#drawio-reviewed-import-and-gesture-file-search-start)

## Mermaid import and Convert Visual Copy

Mermaid .mmd import and Convert Visual Copy use the shared visual document owner. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-import-and-convert-visual-copy-and-gesture-calculator-copy)

## Mermaid Suggestions

Mermaid Suggestions use focus handoff and one undo transaction. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-suggestions-and-gesture-unit-convert-copy)

## Mermaid global Colors

Mermaid global Colors use the source editing owner. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-global-colors-and-gesture-base-convert-copy)

## Visual move snapping

Visual move snapping is implemented. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-move-snapping-and-gesture-text-case-copy)

## Retained structural Mermaid preview

Structural Mermaid preview retains current and stale render results. Small-graph scale remains open for native comparison. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#retained-structural-mermaid-preview-and-gesture-snippet-edit-open)

## Flowchart node authoring

Flowchart Add Node and Node Properties use exact placement with a fallback. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#flowchart-node-authoring-and-gesture-date-arithmetic-copy)

## Flowchart edge authoring

Flowchart Add Edge and Edge Properties use the shared document owner. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#flowchart-edge-authoring-and-gesture-virtual-desktop-switch)

## Mermaid Group authoring

Mermaid Group Add and label editing preserve the stock ID and label. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-group-authoring-and-gesture-stopwatch-commands)

## Mermaid Auto Layout

Mermaid Auto Layout uses the shared layout owner. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-auto-layout-and-gesture-browser-tab-switch)

## Mermaid Direction

Mermaid Direction preserves positions and selection. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-direction-and-gesture-timer-pauseresume)

## Structural editor world-space camera

Structural editor world-space camera handles current and stale preview lifecycle. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#structural-editor-world-space-camera-and-gesture-media-control)

## Structural canvas selection

Structural canvas selection checks the same press and release target and painted map. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#structural-canvas-selection-and-gesture-tempfile-createopen)

## Structural node drag

Structural node drag checks the exact drag threshold. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#structural-node-drag-and-gesture-clipboard-history-open)

## Mermaid Remove Selection/Select All

Mermaid Remove Selection/Select All use the checked selection and undo owner. Native, visual and formal acceptance remain pending. Nextest reports 389/389 passed. [Verification](../VALIDATION_LOG.md#mermaid-remove-selectionselect-all-and-gesture-task-manager-open)

## Mermaid keyboard nudge

Mermaid keyboard nudge uses the current graph sequence. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-keyboard-nudge-and-gesture-json-utility-open)

## Mermaid Templates

Mermaid Templates use the shared document owner. Native, visual and formal acceptance remain pending, including child IME/capture and deferred auto compare. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-templates-and-gesture-diff-open)

## Legacy Mermaid Preview recovery

Legacy Mermaid Preview recovery uses the checked codec state. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#legacy-mermaid-preview-recovery-and-gesture-regex-tester-open)

## Diagram Recents

Diagram Recents record Open after accepted mount, with independent durable saves and shared subscribers and path IDs. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#diagram-recents-and-gesture-xml-toolkit-open)

## Duplicate Recent Diagram

Duplicate Recent Diagram uses the stock parent and filename with exact no-clobber bytes. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#duplicate-recent-diagram-and-gesture-markdown-studio-open)

## Diagram source Tab/Shift+Tab

Source Tab replaces the selection with the stock pinned tab. Shift+Tab removes indentation. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#diagram-source-tabshifttab-and-gesture-date-studio-open)

## Mermaid Show preview

Mermaid Show preview uses the shared preview owner. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-show-preview-and-markdown-cold-gesture-pop-out)

## Mermaid Help Copy/Open

Canonical Mermaid Help Copy/Open passed focused verification. Full Help prose/display and native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#mermaid-help-copyopen-and-deferred-gesture-pop-out)

## Bounded Mermaid Help guide

The Help guide uses bounded scrolling. Native scroll, focus and staged editor checks, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#bounded-mermaid-help-guide-and-clipboard-deferred-pop-out)

## Mermaid Source/Preview splitter

Source/Preview splitter follows stock outer geometry and ratio. Native pointer rebind, popup, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-sourcepreview-splitter-and-gesture-diagram-studio-open)

## Structural Mermaid Inspector/Canvas split

The structural-only split retains independent ratio and scroll and a 300px stacked canvas. Native nested divider/scroll, both Gesture aliases and cold popup, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#structural-mermaid-inspectorcanvas-split-and-gesture-mouse-settings-open)

## Diagram Structure lists

Structure lists retain stale rows. Stale rows remain visible and disabled. Native exact row click/focus and Pinboard settlement, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#diagram-structure-lists-and-gesture-pinboard-list)

## Visual Properties sidebar

Visual Properties retains the right sidebar and ratio. Native sidebar focus/drag, warm/cold Gesture and visual/formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-properties-sidebar-and-gesture-password-open)

## Visual Canvas height

Visual Canvas height retains range, layout and scroll. Native nested scrolling/camera and dock focus, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-canvas-height-and-gesture-convert-panel-open)

## Generic Mermaid editor preview camera

Fit, 100%, Reset, zoom, wheel and pan use the retained natural raster and shared pose. Native clips/wheel/middle delivery, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#generic-mermaid-editor-preview-camera)

## Visual camera shortcuts

Camera shortcuts apply to the focused Visual editor and Viewer canvases. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-camera-shortcuts-and-diagram-studio-enabled)
