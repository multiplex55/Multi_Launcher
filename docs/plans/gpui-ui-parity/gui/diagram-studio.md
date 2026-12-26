# Diagram Studio

G17 owns `diagram-studio`. Exact `diagram studio` emits `diagram:studio` and reaches `DialogCommand::DiagramStudio`. `DiagramDocumentController` owns the active Mermaid or Visual document, file baseline and transitions. The existing diagram session and canvas own source, graph/scene, transactions and history.

| Criterion | Source-backed behavior |
| --- | --- |
| DIAGRAM-01 | Preserve fresh Mermaid opening, current-document refocus, File/Edit/View/Templates/Help, Source/Split/Visual preview and distinct native Visual authoring. Keep suggestions, colors, inspectors, scroll and keyboard focus. |
| DIAGRAM-02 | Mermaid editing preserves exact invalid or unsupported source, labels the last good preview as stale and gates dependent gestures/exports. Visual editing preserves scene selection, tools, hit tests, snapping, zoom, marquee, drag, resize, labels, connectors and exact undo/redo. Escape cancels the current gesture before requesting close. |
| DIAGRAM-03 | Preserve exact document/owner Save/Discard/Cancel for New/Open/Import/Copy/Template/Close. Save As picker cancellation retains the current decision. Preserve canonical persistence, exporter and recent files. Discard delivers only the pending original request. |
| DIAGRAM-04 | Retain appropriate Dock/Pop Out and pin semantics across accepted host changes. [Diagram Viewer](diagram-viewer.md) uses the same current authoritative document and its own camera/host. |
| DIAGRAM-05 | A Note or Markdown fence hands off its bounded exact source and accepted origin. Use source in Markdown returns the current Mermaid text only to that still-current fence and applies one undoable source edit. Source replacement, retired origin or blocked owner rejects stale return. |

Select `diagram_studio_has_one_exact_typed_route`, `diagram_document_source_copy_is_in_memory_bounded_and_uses_dirty_decisions`, `diagram_studio_invalid_source_retains_last_good_preview_and_blocks_visual_edits`, `diagram_studio_visual_canvas_discarded_release_keeps_document_unchanged`, `diagram_studio_visual_canvas_escape_cancels_owned_gesture_before_close`, `diagram_studio_os_viewport_close_requests_cancel_until_dirty_decision`, `markdown_studio_diagram_source_handoff_replaces_exact_fence_as_one_undo` and `markdown_studio_diagram_source_handoff_rejects_changed_origin_source`. `G17-EGUI-DIAGRAM-VIEWER-DRAFT` covers actual Mermaid draft, preview readiness, child route and dirty Cancel/Discard. GPUI has a retained Mermaid workspace with typed activation, checked hosting, file transitions, and bounded raster preview. The GPUI Markdown Studio fence caller and exact return passed focused tests. The Note Editor caller, native replay, fit and camera, native Visual editing and remaining I/O are open.

## GPUI dependency for Markdown fence return

1. Route the typed `DialogCommand::DiagramStudio` action to a retained GPUI workspace. Use `DiagramDocumentController` for the current document, history and dirty replacement decisions. Provide checked attached/native hosting, Source and Split editing with bounded Mermaid rendering, and the file and dirty decisions needed to preserve a draft while opening a source copy. Bind render results to the current document and source; retain and mark the last good result on failure.
2. Connect Markdown Studio preview to the retained Diagram document with an exact source-copy origin. Keep pending and accepted origins distinct through Save/Discard/Cancel. The Use source in Markdown action returns the current Mermaid draft only to the accepted Studio document, host, revision and fence. Replace that fence once through the shared Markdown history and reject a stale origin.

The same G17 owner still delivers the Note caller, native Visual editing, viewer and companion surfaces, and the remaining Diagram file, export and windowing criteria. [Markdown Studio handoff](markdown-studio.md) · [G17 goal](../goals/G17-diagram-studio.md) · [Windowing contract](../DAILY_DRIVER_WINDOWING.md)

Visual authoring supports basic creation, guarded drag, file operations, undo/redo and Fit view. Advanced editing, pan/zoom and native acceptance remain pending. [Verification](../VALIDATION_LOG.md#date-arithmetic-and-visual-diagram-authoring)

Visual editing adds multiselection, connectors, grouping, properties and viewport controls with guarded rehost. Manual routing, layers, presets, images and full properties remain pending. [Verification](../VALIDATION_LOG.md#schedule-preparation-and-advanced-visual-editing)

Bounded PNG/JPEG import uses checked document publication and off-thread hydration. [Verification](../VALIDATION_LOG.md#password-policy-and-visual-image-import)

## Layer commands checkpoint

Add, Back and Forward layer operations use the shared transaction and undo owner. Exact selection and current layer revision protect stale commands. Dirty and active drag checks protect document consistency. Focused verification passed. Native interaction, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diagram-layers-and-gesture-health-add)

## Manual connector routes checkpoint

Manual connector Add, Remove and Reset operate through shared geometry and transaction ownership. Exact selection, revision and route checks, cubic and point limits, undo and persistence apply. Focused verification passed. Native connector interaction, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#manual-connector-routes-and-calculator-quick-tools)

## Connector point dragging checkpoint

Manual connector point dragging uses shared handles and geometry, with exact original route, camera, mount, selection and capture checks. Validated preview and fast release settle one undoable transaction. Focused verification passed. Native connector interaction, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#connector-point-dragging-and-terminal-omni-quick-tools)

## Connector endpoint reconnect checkpoint

Connector endpoint reconnect uses shared target hit testing and rotated anchors, with frozen original route, camera, capture and selection. It preserves the route and opposite endpoint, checks the preview and commits one undoable transaction. Focused verification passed. Native connector interaction, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#connector-endpoint-reconnect-and-cold-omni-quick-tools)

## Resize and rotate checkpoint

Individual and multiselection resize and rotate use shared expanded-selection and pivot geometry, frozen capture and validated preview. Each completed operation commits one undoable transaction. Focused verification passed. Native interaction, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diagram-resize-and-rotate-and-designer-temporary-files)

## Visual presets checkpoint

Visual presets include primitive filtering, stable selected ID, first-survivor selection, stock 150 square grid and default layer. The shared undo, persistence and projection owner protects preset application. Focused verification passed. Native interaction, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-presets-and-listed-temporary-file-quick-tools)

## Visual canvas clipboard checkpoint

Visual canvas Select All, Copy, Cut, Paste and Delete use shared scene fragments and transactions with exact document, mount, revision, selection, native foreground and focus checks. Cut writes before deletion and repeat Paste offsets only identical text. Completed mutations use shared undo. Focused verification passed. Native clipboard interaction, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-canvas-clipboard-and-terminal-process-switch-quick-tools)

## Visual alignment and distribution checkpoint

Visual alignment and distribution use shared expanded-group and rotated-bound geometry, current selection and revision checks and one undo transaction. Distribution requires three selection roots. Focused verification passed. Actual desktop interaction, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-alignment-and-distribution-and-live-screenshot-pins-list)

## Visual minimap

Independent clipped minimap cameras leave document dirtiness and undo unchanged. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-minimaps-and-direct-gesture-associations)

## Authoring template Save As

Exact mode, mount, source and dirty draft guard linked Save As with active pointer and IME ownership. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diagram-authoring-templates-and-gesture-clipboard-modify)

## Visual marquee selection

The clipped drag threshold preserves the primary selection. Marquee changes selection without modifying the document or undo history. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-marquee-and-gesture-clipboard-undo)

## Inline visual labels

Double-click a primitive to edit its label in the canvas. Enter commits, Escape cancels and Shift+Enter inserts a newline. Editing shortcuts and IME remain with the field. Connectors open Properties. The minimap takes priority over artwork beneath it. Stale document or selection receipts prevent commit. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#inline-visual-labels-and-gesture-snippet-run)

## Visual Object picker

Choose an object by its stable identity to select it when artwork overlaps or lies outside the viewport. Properties uses the existing checked document owner. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-object-picker-and-prompted-gesture-snippet-run)

## Visual frame membership

Assign selected objects to a frame, reparent them or detach them through the existing document transaction. Undo restores the previous parent relationships. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-frame-membership-and-gesture-window-search-switch)

## Visual containers and swimlanes

Standalone containers and horizontal and vertical swimlanes can be authored in the canvas. Native, visual and formal acceptance remain pending. Compact-height native reachability remains open. Focused verification passed. [Verification](../VALIDATION_LOG.md#standalone-frames-and-gesture-timestamp-copy)

## Lane orientation

Horizontal and vertical lane orientation is available. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#lane-orientation-and-gesture-ip-copy)

## Connector Properties endpoints

Edit connector endpoints through Properties. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#connector-endpoints-and-gesture-clipboard-modify-open)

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

Camera shortcuts apply to the focused Visual editor and Viewer canvases. Native, visual and formal acceptance remain pending.

## Diagram Studio Enabled

Diagram Studio Enabled retains the dirty Settings draft. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-camera-shortcuts-and-diagram-studio-enabled)
