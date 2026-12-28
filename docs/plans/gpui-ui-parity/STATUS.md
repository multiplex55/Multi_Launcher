# GPUI parity continuation status

## Current continuation

Paused by user request after the current G06 batch. After `a68147fa1`, checked Link, Mouse, Color Picker, Stopwatch and Pinboard membership was implemented and statically reviewed. All 153 focused Nextest checks passed. See [the receipt](VALIDATION_LOG.md#g06-pointer-and-session-membership). GPUI has not been rebuilt for this batch. On user resumption, apply the revised execution policies before reconciling HEAD and running `cargo build --locked --jobs 1 --profile fast-dev --bin multi_launcher`, then paired GPUI replay using the disposable fixture below.

Use `target/fast-dev/multi_launcher.exe --ui=gpui` with working directory `target/gpui-pointer-members-a68147fa1/gpui` and TEMP/TMP set to its temp directory. The unused seed is SHA-256 `8CDA109C8DBCB97A9B80E9D9A520A662A7F8E633F1F971FA9532F3DF36A35EBB` with Paste Sequence Next and Cancel unset. Follow the [exact stock replay sequence](VALIDATION_LOG.md#g06-pointer-and-session-membership) and match the stock [captures](evidence/visual/plugin-editor/README.md#pointer-and-session-membership). GPUI runtime, the separate Search capability-only pending activation race and remaining providers remain open. Candidates include Favorites with watcher cold enablement, Clipboard, Recording, Screenshot and Screen Draw. Live operations and full visual and accessibility acceptance remain open.

P0.05 still needs cross-window Explorer drag evidence because the controller stopped the drag. P0.12 needs a physical numpad with both Num Lock states. P0.13 needs hardware F2 in the mixed-DPI scenario. P0.18 needs physical gesture press, movement and release because injected events are intentionally ignored. See [blockers](BLOCKERS.md) and the [execution gates](EXECUTION.md).

All owned replay windows closed. The local Nextest transcript remains at `target/gpui-local-members-aa1ae5a4e/pointer.log`. Settings checkbox focus reporting and the prior transient shutdown handle diagnostic remain open. Keep one heavy Cargo process and one native desktop controller. Use the [stable Windows test applications and disposable fixture policy](EXECUTION_DIRECTIVE.md#stable-windows-test-applications) for the next replay.

## Historical context

The entries below preserve earlier checkpoints and evidence. Resume from the current continuation above and reconcile it with the checkout.

## Query List Calendar Search

On `feat/gpui-ui-parity` after `e02135762`, Query List admits checked Calendar Search. Paired Windows replay verified the same Jump hint, Calendar query, fixture event and persisted day. The corrected candidate matched both stock outcomes. Event selection returned to Dashboard with a blank search when enabled, and retained Calendar results when disabled. Focused verification passed 122/122. Continue with Jump hint placement. Paired saved-document Jump opened the exact disposable VS Code tab in both frontends. [Document replay](VALIDATION_LOG.md#g23-query-list-saved-document-jump-windows-replay) · [Calendar replay](VALIDATION_LOG.md#g23-query-list-calendar-search)

## Utility Window Sizes search

Matched egui and GPUI exclude Utility Window Sizes from Settings search, while the control remains available by scrolling. The GPUI-only search result experiment was removed. GPUI now aligns search feedback and releases the edit on Escape while keeping Settings open. Shared focused verification passed 109/109. Paired Windows replay verified no-match feedback and Escape focus release in attached and native Settings. IME, UI Automation focus readback and full visual acceptance remain open. [Evidence](VALIDATION_LOG.md#g06-settings-search-feedback-and-escape)

## Query List Properties Jump Windows replay

On `feat/gpui-ui-parity` at `b9b231eac`, paired Windows replay verified parent and Refresh mode Jump in native Query List Properties, dirty query ownership and draft retention through Dock. Attached GPUI chooser Escape and pointer selection also passed. Stock attached chooser, accessibility focus readback and full visual acceptance remain open. [Windows receipt](VALIDATION_LOG.md#p019-query-list-properties-jump-windows-replay)

Paired runtime replay verified Refresh and keyboard activation of the saved Folder row by the resulting Explorer title. Exact Explorer address readback and full visual acceptance remain open. The later saved-document replay is recorded above. [Runtime replay](VALIDATION_LOG.md#p019-query-list-runtime-jump-windows-replay)

## Screen Recorder Setup and attached authoring forms

On `feat/gpui-ui-parity` after verified GitLab parent `7c231793f`, Screen Recorder Setup has hosted Pop Out and Dock. Six attached authoring forms share size persistence and reset. Focused verification passed 224/224. The corrected GPUI candidate passed native close and reopen, duration click and wheel input, chooser Cancel, Dock, independent native sizing and live Settings reset with the draft retained. Matched stock confirmed Utility Window Sizes is outside the search catalog. Corrected positive acquisition and formal acceptance remain open. [Checkpoint receipt](VALIDATION_LOG.md#g06g19-screen-recorder-setup-and-attached-forms)

## System utility sizing and compact resize

On `feat/gpui-ui-parity` after verified GitLab parent `3a6e70744`, Brightness, Volume, CPU Usage List, Data and Recovery and QR Generator use shared attached sizing. QR Generator and Note Graph keep their saved size through compact viewport fitting and resize within the visible cap. Focused verification passed 95/95 after the QR grip correction. Grouped Windows replay covered Hot Folder Manager, Notification Inbox and compact QR resizing. [Verification](VALIDATION_LOG.md#g06-system-utility-sizing-and-compact-resize)

Screen Recorder Setup rehosting is recorded above. Remaining grouped Windows scenarios, live resets, QR native Pop Out, full visual and formal acceptance remain open.

## Attached utility sizing and Macro Windows replay

On `feat/gpui-ui-parity` after verified GitLab parent `aebd10d17`, ten attached utilities use shared size preferences and live reset handling. Focused verification passed 139/139 after review corrections. The next system utility sizing and grouped Windows replay are recorded above. [Verification](VALIDATION_LOG.md#g06-attached-utility-sizing)

Paired Windows replay verified Macro Manager, Text Action Editor and Step Search opening sizes. GPUI retained the Action Editor draft through Dock and Step Search geometry and query through reopen. Catalog sizing differs and stock native content was inconclusive. Remaining prompts, pickers, Recording Review, Annotation, native resets and full visual acceptance stay open. [Macro replay](VALIDATION_LOG.md#g06-macro-child-windows-sizing-replay)

## Print layout and attached utility sizing

On `feat/gpui-ui-parity` after verified GitLab parent `7025b6daf`, Export / Print keeps numeric values visible at minimum size and fits the page to the measured preview area. Screen Recorder Setup, Create Temp File and Temporary File Alias use shared attached size preferences and reset handling. Focused verification passed 91/91. Windows replay verified paired opening sizes, GPUI resize persistence for Setup and Create, and minimum-size Print with a margin edit retained through Dock. [Verification](VALIDATION_LOG.md#g06-print-layout-and-attached-utility-sizing)

Continue the grouped Windows replay for Macro child windows and prompts. Stock Screen Recorder Setup Pop Out, attached layout differences, Temporary File Alias replay, and the three utilities’ live reset replay remain open. Gesture Ignore Window Picker still has no GPUI host. Full visual and formal acceptance remain open.

## Macro prompts and print accessibility

On `feat/gpui-ui-parity` after verified GitLab parent `07b1dbc44`, Macro Parameters and Runtime Prompt have native restore and reset handling. Recording Annotation tracks attached and native sizing. Export / Print includes a fix for the duplicate accessibility node crash. Focused verification passed 40/40. [Verification](VALIDATION_LOG.md#g06-macro-prompts-and-print-accessibility)

Windows replay verified both Note Editors reset together while preserving independent drafts, followed by Dock and separate saves. Settings wheel input stayed within the utility list. UI Automation focus readback remains open. [Note Editor replay](VALIDATION_LOG.md#g06-note-editor-windows-sizing-replay)

The corrected Print candidate opened with accessibility active and retained a changed margin through Dock, Pop Out and live reset. The compact layout correction and replay are recorded above. Macro child and prompt replay remains open. Manual Macro Run parameters remain inline. The later attached sizing checkpoint is recorded above. Gesture Ignore Window Picker still has no GPUI host. Visual and formal acceptance remain open.


## Macro picker and Markdown print sizing

On `feat/gpui-ui-parity` after verified GitLab parent `58390aa3`, Macro Step Search, Window Picker, Launcher Picker and Note Editor and Markdown Studio Export / Print have size persistence and live reset handling. Focused verification passed 66/66. [Verification](VALIDATION_LOG.md#g06-macro-picker-and-markdown-print-sizing)

Rebuild the stable executable and perform paired Windows replay for this and the preceding sizing increment. Reconcile Macro Parameters, Recording Annotation and Runtime Prompt ownership against stock. Keep the stock resizable 480 × 470 screen-recording setup open as a separate presentation gap from the GPUI 300 × 128 compact controller. Gesture Ignore Window Picker still has no GPUI host. Native, visual and formal acceptance remain open.


## Note Editor and Macro child sizing

On `feat/gpui-ui-parity` after verified GitLab parent `d846f9257`, independent Note Editors and Macro Action Catalog and Editor (including Recording Review) have attached and native size handling. Wheel input over the utility size list stays in the list, including at its boundaries. [Focused verification](VALIDATION_LOG.md#g06-note-editor-and-macro-child-sizing) passed 189/190 and the isolated PDF test passed 1/1 unchanged outside the sandbox. The previous candidate verified Reference live reset and Dock only. [Reference replay](VALIDATION_LOG.md#g06-calculation-pad-reference-windows-sizing-replay)

The next increment above covered Macro Step Search, Window Picker and Launcher Picker. Both increments await grouped Windows replay. The Gesture Ignore Window Picker still has no GPUI owner. Native, visual and formal acceptance remain open.

## Calculation Pad child window sizing

Paused at user request for a configuration change on `feat/gpui-ui-parity` after the sizing checkpoint based on verified GitLab commit `5f16bf46a`. Charts, Dependencies, Reference and Sensitivity have attached and native size handling. [Focused verification passed 125/125](VALIDATION_LOG.md#calculation-pad-child-window-sizing). No active worker, build or replay. Six pre-existing untracked files remain untouched. Resume after configuration change by reconciling HEAD and runtime, rebuilding the stable launcher for paired child geometry replay, then checking Macro and Note Editor owners. The previous stable executable predates this batch.

## Launcher first draw and Settings construction

On `feat/gpui-ui-parity` after `f73d1894d`, first draw and opening Settings no longer panic in the disposable Windows replay. Focused checks passed 2/2 and 8/8. Pop Out, persisted Hash Generator reset and Dock worked. [Evidence and limitations](VALIDATION_LOG.md#launcher-first-draw-and-settings-construction). The stable slot is free. Check Macro child windows and independent Note Editor sizing against stock. Gesture Ignore Window Picker still has no GPUI host. Live reset, matched visual and P0 acceptance remain open.

## Hash Generator native reset

Hash Generator window sizing reset binds the current native host. This checkpoint covers window sizing only. Focused verification passed 17/17. Native, visual and formal acceptance and remaining owners are pending. [Verification](VALIDATION_LOG.md#hash-generator-native-reset)

## Image Viewer native reset

Image Viewer reset binds the exact per-instance key, path and observer. Sibling samples drain before shared reset. Factory size is 620 × 480 with minimum 200 × 160. Focused verification passed 20/20. Native, visual and formal acceptance and remaining owners stay pending. [Verification](VALIDATION_LOG.md#image-viewer-native-reset)

## Stable Windows replay slot

The authorized launcher PID 28184 was stopped and the exclusive-open check succeeded. The fresh stable build completed successfully. Neither executable was launched for paired replay, so native evidence remains pending. See the [build receipt](VALIDATION_LOG.md#stable-replay-build).

## Note Editor child forms live native reset

Three exact child kinds bind multi-instance parent, form and observer authority. Siblings drain before shared size resets. Factory size is 460 × 460 with minimum 320 × 220. Draft and focus remain intact. Focused verification passed 138/138. Native, visual and formal acceptance and other owners remain pending.

## Gesture Bind Action and Settings window picker live reset

Gesture Bind Action and the Gesture Settings window picker bind the exact lease or epoch, parent and current native host. Reset preserves form state and focus and resumes after an unchanged drag. Focused verification passed 48/48. No live GPUI geometry owner was found for the separate ignore picker key. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#gesture-bind-action-and-settings-window-picker-live-reset)

## File Preview live native reset

File Preview reset binds the exact parent, child, current load and host receipt. Both creation paths use 860 × 620 with minimum 320 × 240. Stale transitions and active gesture, position and size precedence are covered by the repair. Focused verification passed 124/124. Native, visual and formal acceptance and other native owners remain pending.

## Calculation Pad dedicated native reset

Calculation Pad reset binds the exact current host with separate editor and observer mounts. Factory size is 1080 × 760 with minimum 500 × 380. Reset retains editor, recovery and focus. Focused verification passed 18/18. Native, visual and formal acceptance and other native owners remain pending.

## Settings and XML dedicated native reset

Settings and XML reset bind the exact current shell and XML owner. Settings uses creation-time factory height, retains its draft, avoids activation and handles pending drag. Focused verification passed 37/37. Native, visual and formal acceptance remain pending. Other native owners remain pending.

## Clipboard Modify and Calendar native reset routing

Clipboard Modify and Calendar Event Editor/Details use shared native reset routing with current dynamic child mount and key. Factory sizes are 900 × 640 and 560 × 540 respectively. Focused verification passed 12/12. Real native, visual and formal acceptance remain pending. Other dedicated hosts remain pending.

## Utility Window Sizes Settings

The shared catalog preserves stock choices and keys. Settings apply accepted resets immediately and retain stock Retry. Live matched docks and the generic opt-in native path use the catalog. Custom native owners remain pending. Active-drag completion is a no-op after reset. Position-only native reset preserves size, and newer native resize supersedes older work. The initial scoped run passed 244/245. The corrected Notes scroll index passed its exact 1/1 rerun. Specialized native owners and native, visual and formal acceptance remain pending.

## Visual camera shortcuts and Diagram Studio Enabled

G17 camera shortcuts apply to the focused Visual editor and Viewer canvases. P0.14 Diagram Studio Enabled retains the dirty Settings draft. Focused verification passed 432/432. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#visual-camera-shortcuts-and-diagram-studio-enabled)

## Generic Mermaid editor preview camera

Fit, 100%, Reset, zoom, wheel and pan retain the natural raster and shared pose. Focused verification passed 343/343. Native clips/wheel/middle delivery, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#generic-mermaid-editor-preview-camera)

## Bare Tmp Gesture Open

Exact bare Tmp Gesture Open retains the distinct form and draft. No file write is requested. Focused verification passed 73/73. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#bare-tmp-gesture-open)

## Exact Timer/Alarm Guided Gesture Open

Exact bare Timer/Alarm Guided Open uses a strict receipt and opens the existing dialog without scheduling. Focused verification passed 103/103 after rollback and geometry corrections. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#exact-timeralarm-guided-gesture-open)

## Explicit Quick Notes reload Gesture

The note reload and notes reload routes use the existing worker, a single epoch and audit on success. Focused verification passed 66/66. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#explicit-quick-notes-reload-gesture)

## Passive Paste Sequences Gesture Open

Exact rank-zero Paste Sequences Gesture Open supports paste, paste open, paste :open and paste:open. Retained warm and cold admission avoids playback and clipboard actions. Focused verification passed 242/242. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#passive-paste-sequences-gesture-open)

## Quick Notes exact Gesture Open

Exact bare note and notes Gesture Open retains filter and draft. Source review covers checked cold and warm admission without write or clipboard effects. Focused verification passed 121/121 after corrections. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#quick-notes-exact-gesture-open)

## Calculation Pad exact Gesture Open

P0.11/P0.18 Calculation Pad Gesture Open uses retained editor and recovery authority. Source review covers warm focus and rollback when settlement fails. No evaluation or clipboard action is requested. Focused verification passed 63/63 after review corrections. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#calculation-pad-exact-gesture-open)

## Visual Canvas height and Gesture Convert Panel Open

Visual Canvas height retains range, layout and scroll. Convert Panel Gesture Open uses stock raw-prefix rank-zero behavior. This scope performs no explicit conversion or clipboard action. Focused verification passed 417/417. Native nested scrolling/camera and dock focus, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#visual-canvas-height-and-gesture-convert-panel-open)

## Visual Properties sidebar and Gesture Password Open

Visual Properties retains the sidebar on the right and its ratio. Exact Gesture Password Open avoids generation or copying. Focused verification passed 405/405. Native sidebar focus/drag, warm/cold Gesture and visual/formal acceptance remain pending. [Verification](VALIDATION_LOG.md#visual-properties-sidebar-and-gesture-password-open)

## Diagram Structure lists and Gesture Pinboard List

Diagram Structure lists and exact Gesture Pinboard List passed focused verification 384/384. Stale rows remain visible and disabled. No capture or clipboard effects were performed. Native exact row click/focus and Pinboard settlement, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#diagram-structure-lists-and-gesture-pinboard-list)

## Structural Mermaid Inspector/Canvas and Gesture Mouse Settings Open

The Inspector/Canvas split applies to structural Mermaid only, with independent ratio and scroll and a 300px stacked canvas. Exact two-alias Mouse Settings Gesture Open retains the mouse draft and section. Focused verification passed 418/418. Native nested divider/scroll, both Gesture aliases and cold popup, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#structural-mermaid-inspectorcanvas-split-and-gesture-mouse-settings-open)

## Mermaid Source/Preview splitter and Gesture Diagram Studio Open

G17 Mermaid Source/Preview splitter follows stock outer geometry and ratio. G21 exact Diagram Studio Gesture Open preserves the distinct Viewer origin. Focused verification passed 356/356. Native pointer rebind, popup, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#mermaid-sourcepreview-splitter-and-gesture-diagram-studio-open)

## Bounded Mermaid Help guide and Clipboard deferred Pop Out

The bounded scroll Help guide and Clipboard History/Modify deferred cold Pop Out passed focused verification 663/663. Cancellation binds the exact live editor and avoids premature clipboard reads. Native scroll, focus and staged editor checks, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#bounded-mermaid-help-guide-and-clipboard-deferred-pop-out)

## Mermaid Help Copy/Open and deferred Gesture Pop Out

Canonical Mermaid Help Copy/Open and JSON, Diff and Regex deferred cold Gesture Pop Out passed focused verification 610/610. Full Help prose/display, writer-acquisition revocation/popup and native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#mermaid-help-copyopen-and-deferred-gesture-pop-out)

## Mermaid Show preview and Markdown cold Gesture Pop Out

G17 Mermaid Show preview and G21 Markdown cold Gesture Pop Out lease repair are implemented. The matrix and rollback model cover the repair. Focused verification passed 409/409. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#mermaid-show-preview-and-markdown-cold-gesture-pop-out)

## Diagram source Tab/Shift+Tab and Gesture Date Studio Open

G17 source Tab and Shift+Tab follow the stock pinned-tab selection replacement and Shift+Tab removal behavior. G21 exact Date Studio Open is implemented. Focused verification passed 395/395. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#diagram-source-tabshifttab-and-gesture-date-studio-open)

## Duplicate Recent Diagram and Gesture Markdown Studio Open

Duplicate Recent Diagram and Gesture Markdown Studio Open are implemented. Focused verification passed 395/395. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#duplicate-recent-diagram-and-gesture-markdown-studio-open)

## Diagram Recents and Gesture XML Toolkit Open

Diagram Recents load/filter/record/open and Gesture XML Toolkit Open are implemented. Focused verification passed 342/342. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#diagram-recents-and-gesture-xml-toolkit-open)

## Legacy Mermaid Preview recovery and Gesture Regex Tester Open

Legacy Mermaid Preview recovery and Gesture Regex Tester Open are implemented. Focused verification passed 529/529 after fixture correction. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#legacy-mermaid-preview-recovery-and-gesture-regex-tester-open)

## Mermaid Templates and Gesture Diff Open

Mermaid Templates and Gesture Diff Open are implemented. Focused verification passed 358/358. Child IME/capture and deferred auto compare remain pending native, visual and formal acceptance. [Verification](VALIDATION_LOG.md#mermaid-templates-and-gesture-diff-open)

## Mermaid keyboard nudge and Gesture JSON Utility Open

Mermaid keyboard nudge and grouped Gesture JSON Utility Open are implemented. Focused verification passed 346/346. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#mermaid-keyboard-nudge-and-gesture-json-utility-open)

## Mermaid Remove Selection/Select All and Gesture Task Manager Open

Mermaid Remove Selection/Select All and Gesture Task Manager Open are implemented. Nextest reports 389/389 passed. The raw process exit code was unavailable after session reset. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#mermaid-remove-selectionselect-all-and-gesture-task-manager-open)

## Structural node drag and Gesture Clipboard History Open

Structural node drag and bare Gesture Clipboard History Open are implemented. Focused verification passed 342/342. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#structural-node-drag-and-gesture-clipboard-history-open)

## Structural canvas selection and Gesture Tempfile Create/Open

Structural canvas selection and Gesture Tempfile Create/Open are implemented. Focused verification passed 444/444. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#structural-canvas-selection-and-gesture-tempfile-createopen)

## Structural editor world-space camera and Gesture Media control

Structural editor world-space camera and Gesture Media control are implemented. Focused verification passed 381/381. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#structural-editor-world-space-camera-and-gesture-media-control)

## Mermaid Direction and Gesture Timer Pause/Resume

Mermaid Direction and Gesture Timer Pause/Resume are implemented. Focused verification passed 371/371. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#mermaid-direction-and-gesture-timer-pauseresume)

## Mermaid Auto Layout and Gesture Browser Tab Switch

Mermaid Auto Layout and Gesture Browser Tab Switch are implemented. Focused verification passed 387/387. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#mermaid-auto-layout-and-gesture-browser-tab-switch)

## Mermaid Group authoring and Gesture Stopwatch commands

Mermaid Group Add/label and grouped Gesture Stopwatch commands are implemented. Focused verification passed 379/379. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#mermaid-group-authoring-and-gesture-stopwatch-commands)

## Flowchart edge authoring and Gesture Virtual Desktop Switch

Flowchart Add Edge and Edge Properties and Gesture Virtual Desktop Switch are implemented. Focused verification passed 368/368. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#flowchart-edge-authoring-and-gesture-virtual-desktop-switch)

## Flowchart node authoring and Gesture Date Arithmetic Copy

Flowchart Add Node and Node Properties and Gesture Date Arithmetic Copy are implemented. Focused verification passed 648/648. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#flowchart-node-authoring-and-gesture-date-arithmetic-copy)

## Retained structural Mermaid preview and Gesture Snippet Edit Open

Retained structural Mermaid preview and named Gesture Snippet Edit Open are implemented. Focused verification passed 445/445. Small-graph scale and native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#retained-structural-mermaid-preview-and-gesture-snippet-edit-open)

## Visual move snapping and Gesture Text Case Copy

Visual move snapping and Gesture Text Case Copy are implemented. Focused verification passed 645/645. Text Case uses literal GPUI matching. Stock reserved-looking behavior needs native comparison. PID28184 still holds the stable executable. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#visual-move-snapping-and-gesture-text-case-copy)

## Mermaid global Colors and Gesture Base Convert Copy

Mermaid global Colors and Gesture Base Convert Copy are implemented. Focused verification passed 641/641. Native, visual, injected clipboard and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#mermaid-global-colors-and-gesture-base-convert-copy)

## Mermaid Suggestions and Gesture Unit Convert Copy

Mermaid Suggestions and Gesture Unit Convert Copy are implemented. Focused verification passed 627/627. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#mermaid-suggestions-and-gesture-unit-convert-copy)

## Mermaid import and Convert Visual Copy and Gesture Calculator Copy

G17 .mmd import and Convert Visual Copy and P0.18 Gesture Calculator scalar Copy are implemented. Focused verification passed 390/390 and 109/109 after the late prompt correction. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#mermaid-import-and-convert-visual-copy-and-gesture-calculator-copy)

## Draw.io reviewed import and Gesture File Search Start

Draw.io reviewed import/copy/Open and exact scoped Gesture File Search Start are implemented. Focused verification passed 875/875 after correction. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#drawio-reviewed-import-and-gesture-file-search-start)

## Draw.io export review and Gesture Todo edit Open

Draw.io export review/publish and Gesture Todo edit Open are implemented. Focused verification passed 331/331 after corrections. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#drawio-export-review-and-gesture-todo-edit-open)

## Rendered Mermaid export and Gesture Calendar Open

Rendered Mermaid SVG/PNG export and bare Gesture Calendar Open are implemented. Focused verification passed 410/410 after a fixture correction. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#rendered-mermaid-export-and-gesture-calendar-open)

## Mermaid source export and Gesture Timer Start/Alarm Set

G17 Mermaid .mmd source export and G21 Gesture Timer Start/Alarm Set are implemented. Focused verification passed 669/669. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#mermaid-source-export-and-gesture-timer-startalarm-set)

## Visual SVG and PNG export and Gesture Note Open

G17 Visual SVG and PNG export and G21 rank-zero existing Note Open are implemented. Note Open pins the parent before projection and preserves active aliases. Focused verification passed 424/424. Native picker, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#visual-export-and-gesture-note-open)

## Two-click connectors and Gesture Snippets Open

G17 two-click connector authoring and G21 Gesture bare Snippets editor Open are implemented. Focused verification passed 508/508 after a compile correction. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#two-click-connectors-and-gesture-snippets-open)

## Connector Properties endpoints and Gesture Clipboard Modify Open

G17 Connector Properties endpoint editing and G21 Gesture Clipboard Modify Open are implemented. Focused verification passed 654/654. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#connector-endpoints-and-gesture-clipboard-modify-open)

## Lane orientation and Gesture IP Copy

G17 lane orientation and G21 Gesture IP Copy are implemented. Focused verification passed 649/649 with fake network and clipboard effects. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#lane-orientation-and-gesture-ip-copy)

## Visual containers and Gesture Timestamp Copy

G17 adds standalone containers and horizontal and vertical swimlanes. G21 Timestamp Copy uses checked stamped acquired writes with fake clipboard effects. Focused verification passed 639/639. Native, visual and formal acceptance remain pending, including compact-height reachability. [Verification](VALIDATION_LOG.md#standalone-frames-and-gesture-timestamp-copy)

## Visual frame membership and Gesture Window Search Switch

G17 frame assignment, reparenting and detachment use staged selection and the existing SetParent and undo owners. G21 direct Gesture Window Search Switch checks rank zero, native target identity and visibility through asynchronous settlement. Frame staging clears on primary changes and preserves same-primary selection. Focused verification passed 427/427. [Verification](VALIDATION_LOG.md#visual-frame-membership-and-gesture-window-search-switch) Native, visual and formal acceptance remain pending. Elevated inspection still confirms PID28184 holds the stable executable.

## Visual Object picker and prompted Gesture Snippet Run

G17 adds a Visual Object picker for stable-ID selection of overlapping or off-screen objects. G21 extends named Gesture Snippet Run toward prompted and window-title templates. Title fallback and stale prompt feedback corrections passed source review. Focused verification passed 767/767. Native acceptance remains pending. [Verification](VALIDATION_LOG.md#visual-object-picker-and-prompted-gesture-snippet-run) Elevated inspection confirms PID28184 still holds the stable executable.


## Inline visual labels and Gesture Snippet Run

G17 adds inline primitive label editing with focus, composition, document revision and selection guards. Connectors open Properties and the minimap retains double-click priority. G21 admits exact rank-zero named Snippet Run for plain text and supported automatic date, time and clipboard values. The checked writer and delayed dismissal retain the original Gesture authority through the owned query clear. Prompted and window-title snippets remain pending.

Elevated process inspection confirms PID28184 still holds the stable executable. Paired Windows replay and the stable build remain pending, as do native, visual and formal acceptance. Focused verification passed 759/759 with elevated filesystem access after two sandbox filesystem failures. [Verification](VALIDATION_LOG.md#inline-visual-labels-and-gesture-snippet-run)

## Visual marquee and Gesture Clipboard Undo

G17 marquee selection uses clipped drag thresholds and preserves the primary selection. It changes selection only. P0.18 Gesture Undo binds the exact shared Undo record revision and checks one-shot authority at the stamped writer. Stock Undo keeps Search and skips history. Focused verification passed 623/623 with fake clipboard effects. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#visual-marquee-and-gesture-clipboard-undo)

## All-monitor Brightness and Dashboard Diagnostics

G23 System Controls Brightness uses the shared all-target helper with cancellation, partial and unknown outcomes, and readback. Stale Manual state requires refresh. Diagnostics uses retained cache counts and measured GPUI card construction. FPS and presentation frame timing remain unavailable.

Focused verification passed 681/681 after compile corrections. Hardware effects used fakes only. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#all-monitor-brightness-and-dashboard-diagnostics)

## System membership and shared Dashboard Brightness

P0.14 System Enabled controls direct System Search and retires its pending effect authority. Other system action owners remain independent.

G23 adds shared Brightness inventory and pane queue cancellation for read-only display. All-target Brightness Set remains pending. Focused verification passed 685/685 after a visibility correction. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#system-membership-and-shared-dashboard-brightness)

## Recycle membership and System Controls power plan

P0.14 Recycle Enabled retires direct Search review and worker authority across transitions. Dashboard Clean remains independently checked.

G23 System Controls adds checked power plan selection and stock refresh configuration. Brightness effect remains pending. Focused verification passed 658/658. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#recycle-membership-and-system-controls-power-plan)

## SysInfo membership and System Controls

P0.14 SysInfo Enabled retires direct aggregate projections and exact CPU List mounts while retaining the aggregate worker and independent Dashboard System Status cache.

G23 System Controls adds read-only brightness and power plan display and checked master level and mute through the shared lane. Remaining configuration and effects are pending. Scoped verification passed 626/626. The broad run also selected an unrelated native file-transfer test that failed its EA check. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#sysinfo-membership-and-system-controls)

## Media membership and Plugin Home Commands

P0.14 Media Enabled uses the checked membership writer and retires direct Search authority on transitions. Dashboard Now Playing remains independent. Radial Media publication retains its existing unsupported boundary.

G23 Plugin Home supports typed Query Set payloads only. Nonquery commands remain disabled. Search and exact installed chooser routes remain pending. Focused verification passed 684/684. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#media-membership-and-plugin-home-commands)

## Recycle Clean and Now Playing

G23 Recycle Clean uses exact typed Dashboard receipts, confirmation, cancellation and one-shot effect admission. Now Playing provides the four stock media controls and checked settings. Both retain the launcher query and record successful actions only.

Focused verification passed 636/636 after three compile-only corrections. No real cleanup or media effect was performed. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#recycle-clean-and-now-playing)

## Calendar membership and Recycle Bin

P0.14 checked Calendar membership blocks changes during live or retiring Calendar presentations and pending work. Direct Search, pinned and radial receipts are fenced while independent Omni, Dashboard and Date Studio owners remain available.

G23 Recycle Bin uses the shared cache ticket and per-slot refresh scheduling, preserving unavailable state. Clean remains disabled pending its checked effect path. Focused verification passed 635/635. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#calendar-membership-and-recycle-bin)

## Omni Search membership and Windows Overview

P0.06/P0.14 checked Omni Search membership fences old catalog, projection, effect and Quick Tools authority. Direct child providers and shared watchers remain independent. Dirty or busy Omni settings block changes. Re-enable builds fresh authority.

G23 Windows Overview uses shared window discovery with per-slot publication and checked manual refresh. Stale publications are blocked and show_close controls Close visibility. Focused verification passed 828/828. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#omni-membership-and-windows-overview)

## File Search membership and Dashboard Processes

P0.14 File Search membership fences probe, popup, radial and Quick Tools authority through checked persistence. Live or dirty File Search surfaces prevent membership changes. Retired probes drain before a fresh query can take ownership.

G23 adds the stock Processes projection and checked Switch through the shared process cache and native identity owner. Exact settlement controls delivery. Kill remains disabled pending its Dashboard receipt path. The corrected focused run passed 1217/1217. Native PID28184 still holds the stable executable. Desktop and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#file-search-membership-and-dashboard-processes)

## Pinboard controls and Mouse Settings checkpoint

G22 implements checked static pin controls with exact native mount identity and desired/acknowledged state and recovery. Copy and Save retain original pixels under a lease and recheck stale effects. PNG extension appending and no-clobber publication preserve explicit chooser semantics. Live pin evidence remains pending.

Mouse Settings retains typed dock/popout appearance drafts and passive session toggles through the shared controller. Background effects and durable/runtime settlement remain separate. Checked Settings navigation receipts guard admitted section changes. Reset and focused tests are covered. Native, DPI, focus, rendering and formal acceptance remain pending. Coordinator acceptance is pending. [Verification](VALIDATION_LOG.md#pinboard-controls-and-mouse-settings)

## Hot Folder membership and Screen Recorder Desktop/Region/MP4

P0.14 Hot Folder membership reserves the owner and fences pending generations. Known cancellation restores the exact admission gate, unknown outcomes fail closed, and transitions retain the existing driver. Native paused reenable and full transaction evidence remain pending.

G19-C adds Desktop/Region and MP4 setup with stock defaults, exact target validation and owned overlay fencing. Capture retirement drains before permit release. The frozen chooser and no-clobber publication retain exact ownership. Focused Nextest passed 289/289 with a fake backend for capture. Native capture, replay, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#hot-folder-membership-and-screen-recorder-desktopregionmp4)

## Bookmark and Folder membership and contextual Designer Test

P0.14 checked Bookmarks and Folders membership retains owner and watcher authority. Checked authoring, drop and repair guard transitions, and off-thread reconciliation refreshes the exact expected state before settlement. Malformed data retains the last good projection. Omni settings remain independent.

G20 contextual Test captures the pre-open foreground and pointer, including the actual prior radial LastExternal target. Unavailable targets and cursor failures are rejected. Checked switching and closing bind native identity including process birth, with explicit exact-target confirmation and one-shot admission. Focused verification passed 359 tests. Other contextual shapes, native evidence and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#bookmark-and-folder-membership-and-contextual-designer-test)

## Todo membership and Timer Show

P0.14 Todo membership uses checked owner reservations and transition epochs, preserving shared Notes and Dashboard data. G20 Timer Show selects the exact occurrence, preserves drafts, rolls back rejected popup admission and restarts the single-flight tick. Focused verification passed 287/287. Native selection, focus, timing and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#todo-membership-and-timer-show)


## Clipboard Modify preferences and plugin membership

P0.14 adds checked Snippets and Clipboard Modify membership. Exact typed IDs, persistence comparison, transition epochs and prompt and effect guards prevent pending changes from reviving stale operations. Busy hidden editors and prompts refuse membership changes. P0.07 adds sparse Clipboard Modify layout preferences and fresh popout sizing. Retained geometry wins, and size preference states preserve stock behavior. Navigation and split values remain stored without runtime consumers in stock.

Focused Nextest passed 587/587 after correcting startup type inference and two baseline test fixtures. Native clipboard, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#clipboard-modify-preferences-and-plugin-membership)

## Designer Missing and Dashboard Volume

G20 Designer Missing uses the isolated completed scan, exact canonical custom row and checked repair admission. Only a proven clean empty scan permits fallback. G23 Volume adds checked master adjustments, read-only process observations and sparse refresh settings. Relative adjustments reject changed observed levels. COM initialization is balanced and unavailable reads remain distinct from empty sessions.

Focused Nextest passed 412/412. Process writes, mute-active and slider interaction remain pending, along with native, visual and formal acceptance. Stable executable last observed as PID 28184. [G20](goals/G20-radial-interfaces.md) · [G23](goals/G23-dashboard-and-organizers.md) · [Verification](VALIDATION_LOG.md#designer-missing-and-dashboard-volume)


## Designer Note relationships and Dashboard Gesture Health

G20 Designer Note backlinks and mentions use isolated stock projections, exact source binding and checked dispatch. Durable mention validation precedes reveal, and rejected delivery preserves stale visibility rollback. G23 Gesture Health uses the shared cache and bounded visible refresh. Embedded Add collects a cancellable name and checks mount, native window, visibility and successful snapshot through delivery. Existing and remembered popout Add remain pending.

Independent reviews cleared the corrections. Focused Nextest passed 290/290. Native, visual and formal acceptance remain pending. Stable executable last observed as PID 28184. [G20](goals/G20-radial-interfaces.md) · [G23](goals/G23-dashboard-and-organizers.md) · [Verification](VALIDATION_LOG.md#designer-note-relationships-and-dashboard-gesture-health)


## Designer Todo and Dashboard System Status checkpoint

G20 adds checked Designer Todo edit and exact Todo links, plus the existing dialog and query fallback. Snapshot and owner checks protect dispatch and visibility rollback. Mutating commands and other providers remain pending. G23 System Status adds six sparse visibility settings and per-slot refresh scheduling, preserving Clipboard sampling across visibility changes.

Independent reviews cleared navigation admission and scheduling corrections. Focused verification passed 408/408. Native, visual and formal acceptance remain pending, as does coordinator acceptance. Stable executable last observed as PID 28184. [G20](goals/G20-radial-interfaces.md) · [G23](goals/G23-dashboard-and-organizers.md) · [Verification](VALIDATION_LOG.md#designer-todo-and-dashboard-system-status)

## Designer Timer and Dashboard Notes Tags checkpoint

G20 adds checked Timer dialog admission and rollback on stale delivery. Terminal Pause/Resume retains exact occurrence authority. TimerBare opens the existing dialog, and Start/AlarmSet use the checked lane. Valid empty results retain the existing fallback. List/cancel/rm/stopwatch and other routes remain pending where applicable.

G23 adds Notes Tags with stock case-sensitive tag occurrences and ranking, typed sparse count/show_counts properties, version/layout/visibility guards and exact query-only links. Independent visible-only state preserves Recent Notes prefetch compatibility. Independent source reviews cleared both corrections. Focused verification passed 387/387. Native, visual and formal acceptance remain pending, as does coordinator acceptance. Stable executable last observed as PID 28184. [G20](goals/G20-radial-interfaces.md) · [G23](goals/G23-dashboard-and-organizers.md) · [Verification](VALIDATION_LOG.md#designer-timer-and-dashboard-notes-tags)

## Designer File Search and Context Links checkpoint

G20 Designer ExecuteFirst supports File Search with checked workspace Start/SetMode and scoped completion receipts. File Search and Calculator capture baseline authority before projection, including epoch, query and visibility. Valid empty results use the existing fallback. G23 Context Links shares Note and Todo owners, preserves tag counts, ordering and limits, and fills the exact tag query without execution. Version guards and visibility hooks protect delivery.

Source reviews cleared the corrections. Combined default-stack verification passed 832/834; two egui Quick Notes tests overflowed the stack. Both passed separately with process-local stack enlargement. Default-stack failure remains open. Native, visual and formal acceptance remain pending. Coordinator acceptance is open. Stable executable last observed as PID 28184. [G20](goals/G20-radial-interfaces.md) · [G23](goals/G23-dashboard-and-organizers.md) · [Verification](VALIDATION_LOG.md#designer-file-search-and-context-links)


## Radial Todo and typed style checkpoint

G20 adds read-only terminal Todo direct/edit and Links projections using stock provider ranking and filtering. Exact owner, snapshot and ID guard checked native host reveal and action dispatch. Cross-catalog links require the note; attribution occurs once. Direct edit opens the existing editor and introduces no mutation routes.

Designer retains color and opacity and provides typed scalar, offset, alpha and index controls with stock bounds. Font discovery uses system fallback. Resource modes and enums are validated, and unchanged managed resources are preserved. Gallery and fields share exact scope, close, modal and restart admission. The picker rechecks its own token, with one atomic commit per gesture.

Reviews cleared corrections. Focused verification passed 233/233 after two compilation corrections. Native, visual and formal acceptance remain pending, as do Timer, Missing and Temporary files, work area and other remaining providers. Coordinator acceptance remains open. [G20](goals/G20-radial-interfaces.md) · [Verification](VALIDATION_LOG.md#radial-todo-and-typed-style)

## Radial relationships, Todo mentions and appearance gallery

G20 adds independent Note relationship projection using shared scoring and ranking without foreground installation. Exact selected note and source projection guard native open, with one query history. Todo mentions use the durable projection and checked RadialSaved reveal through native, root, modal, focus, restart and configuration guards. Todo direct/edit and Todo Links remain pending.

Appearance gallery retains its explicit destination and exact authored ID. Simple values retain provenance and reset masks. Candidate preview and navigation leave the draft unchanged until atomic Apply, and Cancel retires the candidate. Bounded paged thumbnails retain correlation, cache and interest ownership. Blocked retirement and resource refresh guard stale Apply. Native controls are disabled during candidate preview.

Independent reviews cleared corrections. Focused Nextest passed 222/222. Native, visual, formal acceptance and remaining providers are pending. Coordinator acceptance remains open. [G20](goals/G20-radial-interfaces.md) · [Verification](VALIDATION_LOG.md#radial-relationship-and-appearance-gallery)

## Radial Windows queries and action picker

G20 adds asynchronous Windows terminal discovery and checked switch/close dispatch. Configuration, catalog, membership, invocation and restart witnesses guard results and effects. Window Close uses the destructive action and existing confirmation setting, with a single-use review showing the target title. The Designer adds searchable persisted and contextual actions and typed queries and commands across primary, alternate, center and background slots. Atomic edits preserve close policy and reject stale or conflicting selections. Independent reviews cleared the corrections. The elevated focused suite passed 247/247. File Search, Calculator, relationship and Todo providers, other query owners, bulk editing, tree navigation, native, visual and formal acceptance remain pending. [G20](goals/G20-radial-interfaces.md) · [Verification](VALIDATION_LOG.md#radial-windows-queries-and-action-picker)

## Interactive radial preview and prompted snippets

G20 implements embedded cascade navigation, animated media and live draft refresh using the shared reducer and compositor. Paint receipts fence stale handlers while stable interaction geometry permits clicks across animation frames. Admission and mouse release handling retire stale input. Prompted and system-only snippets use checked identity and the original external context. Invocation receipts guard queued dispatch, prompt submission and copying through restart and native preview takeover.

Independent review cleared the corrections. The corrected broad verification passed 483/483. Active asynchronous query owners, native focus, visual evidence and formal acceptance remain pending. [G20](goals/G20-radial-interfaces.md) · [Verification](VALIDATION_LOG.md#interactive-radial-preview-and-prompted-snippets)

## Radial draft preview and saved actions

G20 adds embedded static draft preview and a guarded native preview lease. An early native update failure retires only the exact live lease with a strictly newer sequence before failure clears frontend exclusivity. Production invocation is suppressed during native preview. Checked dynamic macro and note reveal uses source identity, with macro enablement checked through preparation and dispatch. Saved macro execution carries the exact external keyboard target captured at radial preparation through reveal or direct dispatch; missing targets are rejected. Static re-review cleared both corrections.

Combined focused Nextest passed 357/357 after a test-only boxed Note Editor fixture correction and an elevated PDF filesystem check. Interactive embedded cascades, animation and live refresh, prompted snippets, remaining active asynchronous query owners, native focus and visual evidence, and formal acceptance remain pending. [G20](goals/G20-radial-interfaces.md) · [Verification](VALIDATION_LOG.md#radial-draft-preview-and-saved-actions)

## Radial runtime R1 and MkMacro visual conditions

G20 R1 connects the persisted radial document and routes to a single active invocation. Hook admission preserves passive playback, and legacy polling uses only the authoritative shared route. Controller wake, session, notice, feedback, Show/Close and failure fallback are wired. Preparation is refused and retired until the R2 GPUI preparation, deferred and dispatch bridge is available. Startup uses one validated document and sequence snapshot with disabled and invalid safeguards. R2, Designer, native evidence and formal acceptance remain pending.

G19 adds nested Image/OCR/Pixel conditions with typed fields, the managed existing-asset list and exact mount/generation ownership. Wait Image/Text/Disappear stock presets and the Visual catalog are available. Native nested pickers, import and capture remain pending. Focused verification passed 157/157 and the final runtime snapshot passed 94/94. No native or stable build ran. [Receipts](VALIDATION_LOG.md#radial-runtime-r1-and-mkmacro-visual-conditions)

## Radial startup restoration and MkMacro Pixel actions

## Designer Calculator and Dashboard Browser Tabs checkpoint

G20 Designer ExecuteFirst supports read-only asynchronous Calculator projection with stock ranking, checked shared copy and exactly-once history in both save modes, and valid empty fallback. Other asynchronous, contextual and destructive providers remain open. G23 Browser Tabs uses per-slot scoped plugin ownership, settings revisions, throttling, checked switch receipts and unique completion leases across focus, restart, mount and epoch changes. Properties use typed sparse settings.

Independent reviews cleared synchronous revocation and unique dashboard selection lease corrections. Final focused verification passed 391/391. Native, visual and formal acceptance remain pending; coordinator acceptance is open. Stable application PID 28184 was last observed. [G20](goals/G20-radial-interfaces.md) · [G23](goals/G23-dashboard-and-organizers.md) · [Verification](VALIDATION_LOG.md#designer-calculator-and-dashboard-browser-tabs)

G06 reads the persisted radial startup document and uses the gated shared startup migration in the GPUI path. Settings submenu restore requires an exact confirmation receipt bound to the mount and generation. The shared persisted receipt uses version compare-and-swap, and asynchronous restart reconciles the permit and session. Inert invocation uses the actual document. Live radial runtime, Designer, skin and menu editing remain pending.

G19 adds typed Find Pixel and Check Pixel drafts with stock defaults and legacy bounds, unique search IDs, guarded region, matcher, point and color pickers including rehost binding, RGB picker and swatch, and read-only Test Pixel through the shared backend. Focused fake-backend coverage and review corrections are complete.

The focused union passed 1002/1002. Native, visual and formal acceptance remain pending. No actual effects or stable build ran. [Receipts](VALIDATION_LOG.md#radial-startup-restoration-and-mkmacro-pixel-actions)

## Radial settings and MkMacro Test OCR

G06 implements ordinary Radial enablement, shared tap/hold threshold, default menu, interaction, submenu presentation, safety and global inputs and scope. Current document choices and shared hotkey diagnostics/reservations are checked before Save. Sparse raw values and defaults are preserved with restart classification. Global scope normalization occurs only on explicit disabling. Menu editing, skin and restore actions remain pending. Concurrent document publication can race the pre-save check.

G19 Test OCR performs one read-only recognition or search against the exact draft. The retained annotated image, geometry, selected match and selectable text remain available. Desktop capture requires an explicit overlay gesture in every mode, with owned tokens, retirement and stale receipt checks. Review corrections are incorporated.

Focused Nextest passed 927/927. Native, visual and formal acceptance remain pending. No real effects or stable build ran. [Receipts](VALIDATION_LOG.md#radial-settings-and-mkmacro-test-ocr)

## Notes preferences and MkMacro image search testing

G06 adds note details by default, tag/link preview limit and panel dimensions through sparse checked saves. The live catalog supplies these defaults to new Note Editors. Numeric formatting alone leaves settings clean. Settings search routes to these controls.

G19 adds asynchronous read-only Test Image Search with matched bounds preview, nonmatch/error feedback, stale receipt checks and OCR ownership guards at capture and preview.

Focused Nextest passed 91/91. Native, visual and formal acceptance remain pending. [Receipts](VALIDATION_LOG.md#notes-preferences-and-mkmacro-image-search-testing)

## MkMacro reference capture and Screenshot Editor shortcuts

G19 captures a selected region asynchronously into an in-memory preview with a dedicated name. Save Reference and explicit Replace, Save As or Cancel decisions use guarded receipts and the shared atomic PNG writer. Unsaved previews block competing edits and Apply. Closing the editor cancels the preview. Image search testing remains pending.

G18 adds palette shortcuts 1–5 and bracket thickness adjustment with bounds, focus and modal guards. Undo and redo remain available.

Focused Nextest passed 103/103. Native, visual and formal acceptance remain pending. [Receipts](VALIDATION_LOG.md#mkmacro-reference-capture-and-screenshot-editor-shortcuts)

## Screen Draw exports and MkMacro image actions

G22 supports full and regional Copy, File and Screenshot Editor exports with stock background modes and Finish/Resume. Selector cancellation and terminal retirement protect subsequent requests. Editor handoff is single-use. Controls fit the compact toolbar.

G19 adds Find Image and Click Image drafts with region and matcher selection, managed asset listing and PNG import. Checked chooser and collision receipts guard Replace Existing, Save As and Cancel. The shared store publishes PNGs atomically. Click retains existing output fields without exposing their controls. Reference capture naming/preview and search testing remain pending.

Focused Nextest passed 343/343. Native and visual verification and formal acceptance remain pending. [Receipts](VALIDATION_LOG.md#screen-draw-exports-and-mkmacro-image-actions)


## Clipboard row actions and MkMacro visual previews

G13 adds direct row Edit Entry and Remove Entry with exact occurrence, mount and version receipts and removal confirmation. G19 adds monitor refresh and selection, guarded descriptor and generation receipts, and stock desktop, monitor, window and client preview overlays. Existing drafts load monitor descriptors on admission.

Focused Nextest passed 106/106. Native and visual verification and formal acceptance remain pending. [Receipts](VALIDATION_LOG.md#clipboard-row-actions-and-mkmacro-visual-previews)

## Table files and MkMacro visual actions

G16 opens small and file-backed tables with actual page boundaries. Guarded native pickers, parse and save receipts retire when stale. Save JSON shares the stock atomic writer and source protection with explicit overwrite confirmation.

G19 adds typed CaptureScreenshot and WaitForVisualChange drafts, all region variants, stock numeric bounds, safe settling calculations and guarded window, client and rectangle pickers. Indexed monitor preview is available. Monitor list refresh and nonrectangle previews remain pending.

Focused Nextest passed 179/179. Native, visual and formal acceptance remain pending. [Receipts](VALIDATION_LOG.md#table-files-and-mkmacro-visual-actions)

## Table Utility clipboard and MkMacro virtual desktops

G16 Table Utility supports explicit Paste Text, Copy Selected CSV/TSV/JSON and Copy Previous Valid CSV. Export receipts guard current or prior basis, mount and restart admission. Header and JSON shape controls and automatic JSON fallback feedback are available. File Open/Save remains pending.

G19 adds five stock VirtualDesktop actions. Create, Switch Left, Switch Right and Close Current insert directly through checked catalog offers. Go To uses a typed desktop number with default 1. Legacy zero is clamped in the draft only until Apply. Stock search aliases are included. Reviews cleared after corrections.

Focused Nextest passed 140/140. Native and visual verification and formal acceptance remain pending. [Receipts](VALIDATION_LOG.md#table-utility-clipboard-and-mkmacro-virtual-desktops)


## OCR result actions and MkMacro loop control

G22 OCR copies exact edited nonblank text and clears feedback on edit. Re-capture waits for prior history and worker ownership to retire, guarding publication, query and mount. Replacement sessions have no pending History ownership. G19 Break/Continue insert directly with stock defaults after the last selected row within an enclosing loop. Existing steps retain checked editing. Reviews cleared after corrections.

Focused Nextest passed 106/106. Native and visual verification remains pending. No clipboard/window effects or native build ran. [Receipts](VALIDATION_LOG.md#ocr-result-actions-and-mkmacro-loop-control)

## Folder Size scan details and MkMacro window state

G10 Folder Size shows bounded scan issues from the current publication, with stock path or kind wording and entry/issue counts. Retired publications cannot supply details. G19 adds typed WindowMoveResize and distinct Minimize, Maximize and Restore drafts, preserving optional fields and using shared validation and guarded matcher selection. Static reviews cleared.

Focused Nextest passed 167/167. Native and visual evidence remains pending. Read-only inspection confirmed PID 28184 held the stable executable. Its ownership was unknown and it was preserved. No native build or launch ran. Coordinator acceptance remains pending. [Receipts](VALIDATION_LOG.md#folder-size-scan-details-and-mkmacro-window-state)

## Calendar authoring and MkMacro window actions

Base `f0e8aa0b7` matched GitLab. Calendar ordinary create, edit, delete and duplicate use checked writes. Shared stock recurrence scope transforms bind the exact selected occurrence. Preimage checks and atomic writes preserve unknown metadata. The retained modal preserves draft fields, dirty state and Cancel. Semantic and index IDs remain stable. The opener avoids reentry and pending leases settle across retired mounts.

MkMacro adds typed WindowActivate, WindowClose and WindowWait drafts with stock defaults, optional wait and exact matcher fields. The checked picker shares regex and wait validation with redacted diagnostics. Bounds apply to edited fields while untouched legacy values remain intact. Help explains regex precedence. Tests used disposable state and did not perform real window effects. Reviews cleared.

The focused union passed 141/142 before a test-only first-pass observation corrected a forced-pass click fixture. The exact corrected test passed 1/1. PID 28184 remained at the confirmed stable executable path under elevated read-only inspection and was preserved. No native rebuild ran. Actual editor, native recurrence and window-picker interaction and visual acceptance remain pending. Coordinator acceptance remains pending. [Receipts](VALIDATION_LOG.md#calendar-authoring-and-mkmacro-window-actions)

## Interrupted File Operations and MkMacro clipboard write

Base `c2a734ccd` matched GitLab. Interrupted history loads lazily through the persisted queue. Preview and explicit Discard bind full row equality, exact mount and token. The response drain and Busy state preserve confirmed irreversible discard through rehost, shutdown and terminal response. Unstarted queries settle as Unavailable on shutdown, and actual terminal responses are retained. No Start, approval or filesystem mutation is introduced.

MkMacro WriteClipboardText uses typed literal and reference drafts, the actual prior binding catalog and current revision, and shared safe diagnostics. Untouched values and mode switching, Apply/Cancel and multiline observer transfer have focused coverage. Tests did not execute the clipboard effect. Reviews cleared.

Focused verification passed 62/62 after a test attribute recursion correction and narrow public shared diagnostics. PID 28184 still held the confirmed exact stable executable; ownership remained unknown and the process was preserved. No native rebuild ran. Native and visual GUI acceptance remains pending, as does coordinator acceptance. [Receipts](VALIDATION_LOG.md#interrupted-file-operations-and-mkmacro-clipboard-write)

## File Operations recovery and MkMacro clipboard/prompt drafts

Base `6c15f5e52` matched GitLab. File Operations Center retains durable history summaries and details in pages of 50. Recovery checks the exact receipt, node and eligibility. Retry and Undo show a read-only preview with explicit Queue or Cancel, fresh approval and enqueue, and a separate Start. The global response drain survives close and rehost, retaining the exact enqueuing ticket through terminal response. Preparation alone is cancellable. Receipt IDs remain stable and unique.

Disposable real jobs and receipt recovery cover Undo and Retry, no writes before Start, wrong or stale identities, duplicate decisions, mutation and cancellation. MkMacro adds typed ReadClipboardText and PromptInput drafts with stock defaults and fields, including multiline and copy settings. Shared variable-name validation, redacted errors, checked Apply and transfer observation are covered. Tests did not access the clipboard. Reviews cleared.

The focused union passed 58/59 before a queue assertion was corrected to track the exact later job before and after the first terminal result. The final queue selection passed 2/2. A GPUI attribute recursion compile error was corrected. Stable executable PID 28184 remained running at the confirmed exact path under elevated inspection. Ownership was unknown, so it was preserved. Native receipt recovery and prompt UI remain pending. Interrupted preview and Discard remain separate. Coordinator acceptance remains pending. [Receipts](VALIDATION_LOG.md#file-operations-recovery-and-mkmacro-clipboardprompt-drafts)

## File Operations Center queue and MkMacro direct-open authoring

Base `ee5b6b8cd` matched GitLab. File Operations Center retains root-owned TransferJobs and receipts. Exact review generation, ticket and choices govern approval, including blocked-row Skip. Group choices require compatible selections and retire when selection changes. Queue explicitly approves and enqueues without starting work. A separate Start acts on the current queue, with later additions unarmed. Queue, active and history controls retain exact job identity and support pause, resume, cancel and reorder. Restart and shutdown retain ownership.

MkMacro adds typed OpenFolder and OpenUrl drafts with defaults, roundtrip and validation. The native folder picker checks mount, draft, input and attempt. Interactive and Apply use reviewed authority. No external launch ran.

Reviews cleared. Focused tests passed 82/82 and final queue tests passed 3/3. Frontend approval and enqueue helpers, persistence and failure, mixed blocked/stale choices, no write before Start and byte-identical output/receipt have coverage. Stable build failed to replace the running stable executable, so native queue smoke remains blocked. PID 28184 was preserved because ownership was unknown. No native test used the stale executable. Recovery, Retry and Undo remain next. Full acceptance remains pending. [Receipts](VALIDATION_LOG.md#file-operations-queue-and-mkmacro-direct-open-authoring)

## G15 Charts companion and shutdown diagnostics

Base `9b699907d` matched GitLab. Charts retains the Tools opener and typed vector, sequence and sensitivity sources across five modes. The canonical scene supplies native Line, Rect, Circle and Text rendering, hit testing, pan and zoom. Checked current-image copy uses an injected boundary. Stock options, bar labels, precise RGBA and thickness, distribution keyboard summary and bins, and axis/log/named references are covered. Bar-label edits reject stale exact ChartStamp values. Retained native hosting registration and accessibility IDs are checked. Reviews cleared.

Focused tests passed 94/94 and the stable build passed. Native targeting could not be established safely, so chart interaction, actual clipboard, visual acceptance and graceful shutdown tracing remain pending. Debug-only tracing surrounds existing shutdown awaits and records elapsed time and completion without changing ordering or timeouts. The previous 200 ms shutdown cause remains unlocalized. Enable `debug_logging=true` and `RUST_LOG=info,multi_launcher::shutdown=debug` for a controlled quit trace. Coordinator acceptance remains pending. [Receipts](VALIDATION_LOG.md#g15-charts-companion-and-shutdown-diagnostics)

## Hot Folder registered paths and G15 Sensitivity companion

Base `ed8cea426` matched GitLab. Saved CustomAction admits registered relative/bare and UNC process targets using lexical grammar, preserving literal stock target and arguments and direct/association behavior. The strict local guard remains. Canonical binding, lease, restart and cancellation guard admission. Preview discloses working directory, PATH and network implications. Generic and legacy stock sources remain unsupported.

G15 retains Sensitivity through the Tools opener. Typed input binds LineId and name across revision, reorder and removal. The output chooser is bounded to eight. Canonical metadata and job ownership cover polling, cancellation and current export. Root hosting preserves mount, focus and close ownership. Review corrections cleared.

Focused tests passed 97/97 and the final Sensitivity selection passed 27/27. Corrected GPUI Pop Out/Dock was observed on a disposable profile. Paired visual comparison, native generation/export and diagnosis of the shutdown timeout remain pending. Coordinator acceptance remains pending. [Receipts](VALIDATION_LOG.md#hot-folder-registered-paths-and-g15-sensitivity-companion)

## Hot Folder process targets and Paste Sequences prompt Jump

Base `3b2d1ad76` matched GitLab. Hot Folder saved CustomAction now supports ordinary drive-qualified local regular process targets with exe/com/bat/cmd/ps1/py/sh extensions. Selection shares the stock registered predicate and preserves exact arguments and the stock direct/association helper. Publication lease, restart, fingerprint and file checks guard dispatch. Relative/UNC targets and legacy/generic canonical stock sources remain open.

Paste Sequences adds Jump to the shared editor and named parameter prompt. Requests bind token, stage, mount and host to current eligibility. Field, Submit and Cancel targets receive focus only. Stage changes, close and rehost retire requests. Held controller input transfers across parent, child and return, and shuts down at the root. The existing interceptor consumes owned repeats without synthetic hooks.

Review corrections cleared. Focused verification passed 77/77 after a compile correction. Launch tests use a fake launcher. Native and visual checks and actual external launch remain pending. Coordinator acceptance remains pending. [Receipt](VALIDATION_LOG.md#hot-folder-process-targets-and-paste-sequences-prompt-jump)

## Hot Folder saved launcher and Paste Sequences nested Jump

Base `1fbcff393` matched GitLab. Hot Folder saved CustomAction supports the local executable first launcher route with canonical publication, alias precedence and live membership. Typed binding checks the exact target and fingerprint and retains strong confirmation. Guarded spawn preserves arguments without interpolation. Macro support remains intact. Scripts and other stock sources remain unsupported.

The catalog read lease spans guarded spawn. The shared root effect permit serializes cancellation and competing revocation with admission. Paste Sequences nested source Jump checks the picker kind, open state, catalog generation, visible source ID and insertion eligibility. Search, rows, Insert and Cancel receive focus only. Parent scope retirement, rehosting and close remain guarded, and prompts stay separate.

Reviews cleared and focused verification passed 71/71 after the authority selection correction. The fixture did not start a process. Native and visual checks, actual launcher action and picker key interaction remain pending. Coordinator acceptance remains pending. [Receipts](VALIDATION_LOG.md#hot-folder-saved-launcher-and-paste-sequences-nested-jump)

## Hot Folder macro binding and Paste Sequences Jump

Base `61f126cea` matched GitLab. Hot Folder adds typed MkMacro selection and uses the actual pair-bound GPUI runtime and store. Admission checks the exact ID, transitive fingerprint and runtime-compiled dependencies. Start, cancellation and terminal reporting remain owned by the run. Live capability refresh preserves pause and tripped roots and unrelated existing-only state while recognizing the exact newly valid macro ID and fingerprint. External launcher action verification remains pending.

Paste Sequences adds main Jump controls and saved-row access. Requests check scope, geometry, current IDs, revision and eligibility. Acceptance only focuses the target. Nested, prompt and removal paths suspend reset, retired scopes are rejected immediately, and root dispatch occurs outside the active root update. Reviews cleared. The focused run passed 68/69 before the ambiguous fixture correction, and the corrected exact test passed 1/1. Native and visual checks and actual macro action verification remain pending. Coordinator acceptance remains pending. [Receipts](VALIDATION_LOG.md#hot-folder-macro-binding-and-paste-sequences-jump)


## Hot Folder action authoring and Explorer Tabs folder picker

Base `7f67edead` matched GitLab. Hot Folder authoring supports typed Copy, Move and Rename, scope, trigger, filters, settling and extension controls, and checked destination selection. The full original rule and unsupported external actions are preserved. The read-only preview uses canonical sample metadata and condition, transform and capability checks without dispatch. Stale or unmounted receipts are rejected; enablement retains strong confirmation.

Explorer Tabs adds searchable saved-folder selection with canonical snapshots and exact unique-entry revalidation against the current draft and mount. Labels, aliases, paths, ordering and dirty state are retained. Keyboard and Escape handling, close/remount retirement and hosted stale or duplicate requests are covered.

Reviews cleared after correcting stale Rename inputs on same-kind switches and the extension bound of 4096. Focused verification passed 127/127 and the final warning-cleanup checks passed 2/2. [Receipts](VALIDATION_LOG.md#hot-folder-action-authoring-and-explorer-tabs-folder-picker). Native and visual verification and external Hot Folder dispatch remain pending. Coordinator acceptance remains pending.
## Hot Folder editing and Explorer Tabs saved-list operations

Base `d3e5fa53a` (GitLab verified). Hot Folder edits clone the full original rule and preserve untouched fields. Edits and undo explicitly disable the rule. Delete confirmation checks snapshot, ID and revision, rejects stale or unknown state, and preserves the manager on Cancel or Escape. Only acknowledged deletion permits undo.

Explorer Tabs checks saved-list reorder and deletion, confirms dirty-draft decisions, and takes a fresh asynchronous launch snapshot. Native foreground, focus and modal ownership are rechecked before launch. Job identity, wake, cancellation, reporting and restart ownership persist through terminal completion.

Reviews cleared. Focused verification passed 120/120 after a modal-context borrow correction. [Receipt](VALIDATION_LOG.md#hot-folder-editing-and-explorer-tabs-saved-list-operations). Native visual checks, actual confirmation interaction and real Explorer launch remain pending. The saved-folder picker and advanced Hot Folder action authoring and external dispatch remain open.

## Folder Diff operations and Hot Folder commands

Base `29bec0215`. Folder Diff supports checked CopyLeft/Right and DeleteLeft/Right previews with byte totals, conflicts and errors. Confirmation rechecks roots, selection, generation, mount and window ownership after asynchronous root validation. Operation ownership survives cancellation and matching terminal rescan.

Hot Folder admits stock cached Open/Pause/Resume commands with current capability and membership checks. Runtime acknowledgements and restart guards protect requests. Feedback is scoped to the originating query and command epoch.

Reviews cleared. Focused verification passed 78/78 and the corrected Folder Diff run passed 19/19. Native and visual verification, including actual Recycle Bin interaction, remain pending. See [verification](VALIDATION_LOG.md#folder-diff-operations-and-hot-folder-commands).

## Search/Replace hosting and Downloads Triage

Base `c73b20cb7`. Search/Replace retains its view and preview across checked native Pop Out/Dock. Mount and window guards protect deferred actions, root focus is restored on Dock, and picker and restart guards remain active. Hosted tests verify result, approval and candidate retention. Downloads Triage supports root selection and Windows Downloads reset through canonical profile persistence, with search, filters, grouping and sorting. Original row identities and selection survive view changes. Pending Inspect and ZIP receipts are retired when the view changes, and Refresh is blocked during root selection.

Both reviews cleared. Focused Nextest passed 52/52 and the final hosted transfer test passed 1/1. The stable build passed. GPUI Pop Out/Dock was observed, with exact field retention and paired visual comparison still pending. Downloads mutations remain pending. See [verification](VALIDATION_LOG.md#searchreplace-hosting-and-downloads-triage).

## Historical checkpoint

Base `4c786eb64`. Direct pinned Dashboard Todo queries use checked unique IDs and publication-aware handoff, including the focus epoch. Dialog/View navigation is supported and Fill Query remains independent. Mutation routes remain pending. Search/Replace now filters and sorts result files and supports visible-only bulk approval while retaining hidden approvals and inspected files. Both reviews cleared. Focused Nextest passed 50/50. See [verification](VALIDATION_LOG.md#dashboard-todos-and-searchreplace-results). Native and visual gates remain pending.

Prior checkpoint `3fe159f92`. Direct pinned Dashboard Notes now uses isolated search projections with checked Open authority and feature, note and Todo stamps. Backlinks and mentions use the shared relationship projection. Search/Replace now exposes regex, case sensitivity, capture substitution and advanced filters through the shared preview engine. Independent reviews cleared both slices. Focused Nextest passed 49/49. Native interaction and visual checks remain pending. See [verification](VALIDATION_LOG.md#dashboard-notes-and-searchreplace-modes).

## Historical continuation

GitLab and the local branch matched at `7f7b83024f79950fd7ecf60f2b6f15f692816963` before current changes. Batch Rename now retains its journal and Activity Center across pane lifetime, with frozen mount/revision-bound confirmation and shared guarded Apply/Undo/Recovery. Escape dismisses confirmation. Disposable hosted tests passed for stale, canceled and duplicate decisions, Apply/Undo and close/reopen. Checked native host integration is implemented. Native Pop Out/Dock replay remains pending.

Saved documents use guarded direct process launch for nonblank arguments and shell association for blank arguments. Omni, History and Dashboard retain current authority checks. Stale rows and favorite aliases remain rejected. Native verification remains pending. See [verification](VALIDATION_LOG.md#guarded-batch-rename-and-saved-document-arguments).

Continue priority-ordered source work and native gates. The MkMacro native attempt was limited by controller cropping. Preserve the ordered P0 activation and FileOps queue and untracked workspace JSON. Weekly allowance telemetry was unavailable.

## Historical snapshot and resume

- This handoff is based on repository snapshot `fefff528430e579f39f871710dc5852c0500b270`. Continue on `feat/gpui-ui-parity` tracking `origin/feat/gpui-ui-parity`, but first reconcile the actual branch, HEAD, index, working tree, remotes, and worker/native/build ownership as required by [EXECUTION.md](EXECUTION.md#mandatory-startup-and-resumption). The snapshot SHA is a reference, not a claim about the checkout's current HEAD.
- Previous state: paused at the user-requested Notes Reload checkpoint after focused tests, independent re-review and a locked release build. The ordered P0 and G07/G11 native replay queue remains open. No G00–G26 scope or acceptance gate is waived. The previous full status narrative is preserved in [archive/STATUS-2026-12-17.md](archive/STATUS-2026-12-17.md); targeted receipt lookup is in [EVIDENCE_INDEX.md](EVIDENCE_INDEX.md).

The stop checkpoint has been lifted. Current HEAD is `83ce24e628d770ff0ac3ae99530029dd3ce08084` at activation preflight, matching live GitLab development readback. Main matches `195902cef68f3bce54eff357517fe634a47cb365`. The stable fast-dev build passed. Paired activation preflight remains controller-limited, as recorded in the [validation receipt](VALIDATION_LOG.md#paired-activation-preflight-2026-12-19). P0.18 eight-direction authoring passed 16/16 focused tests and review. Native and visual comparison remain pending. Settings Grid Rows and Plugin Opt-Out passed focused verification and review. FileOps paired direct preflight reached Duplicate Review; host and full workflow gates remain open. Direct Pop Out/Dock correction passed 14/14 focused tests and architectural re-review. Post-correction GPUI direct Pop Out/Dock and picker retention were verified in the [paired replay](VALIDATION_LOG.md#file-operations-paired-rehost-replay-2026-12-19). Stock native retention and hidden-root/tray rollback remain pending.

Phase A3 Notes Reload paired preflight confirmed the egui receipt. GPUI execution remains unproven pending discrepancy investigation. Dirty-draft deferred refresh remains open. See the [receipt](VALIDATION_LOG.md#paired-notes-reload-preflight-2026-12-19).

Phase A3 Calculation Pad Reference preflight observed GPUI category and type filtering. Stock child capture, keyboard and scroll behavior, and baseline comparison remain open. Quick Notes wrapping and Escape remain unverified. See the [receipt](VALIDATION_LOG.md#paired-calculation-pad-reference-preflight-2026-12-19).

The stronger [Notes Reload effect replay](VALIDATION_LOG.md#notes-reload-effect-replay-2026-12-19) left effect readback unproven in both frontends. GPUI watcher activity preceded Reload. Dirty-draft deferral remains pending. FileOps source commit `216ca51a388d755c8056449143d870465d481156` was verified on GitLab. The new stable build and paired GPUI direct rehost replay passed their scoped checks. Stock native retention and Dock, hidden-root/tray rollback and broader workflows remain open. See the [rehost replay](VALIDATION_LOG.md#file-operations-paired-rehost-replay-2026-12-19).

Phase A3 [paired Run Program authoring replay](VALIDATION_LOG.md#paired-run-program-authoring-replay-2026-12-19) observed creation, apply and save in both frontends. GPUI Cancel restored defaults. Stock Cancel, saved Program conversion and Note Editor Find remain unverified. No program ran.

Phase A3 [paired Note Editor Find and Quick Notes Todo replay](VALIDATION_LOG.md#paired-note-editor-find-and-quick-notes-todo-replay-2026-12-19) verified Find/Next/Escape and menu dismissal with row retention. Keyboard focus return and full visual acceptance remain open.

G11 FileOps draft authoring passed 42/42 elevated focused tests and independent re-review. Native queue and recovery remain pending. See the [checkpoint receipt](VALIDATION_LOG.md#g11-file-operations-draft-authoring-checkpoint). The historical pause is recorded in the [pause report](../execution/standalone/gpui-daily-driver-stabilization/stalls/20261219T232125Z.md).

## Native queue and next source slice

Items 1–2 remain the ordered native replay queue. The completed source slices
below do not close or defer those gates. Keep known foundational defects ahead
of breadth work and do not mark pending native criteria accepted.

1. **P0 native activation and focus, first.** Rebuild the stable launcher from the reconciled checkout, record its SHA-256, and use that same artifact for explicit `--ui=egui` and `--ui=gpui` runs in separate disposable profiles. With both Paste Sequences shortcuts disabled, activate from another app and type immediately without clicking; cover repeated hotkey, minimized-window, virtual-desktop, and plugin-focus/query behavior against egui. The previous artifact (`77B30558F3D438B7B247C39113470B53F2504DFE188F2D8882E65728A56B3CE4`, built from `6bf45194f`) predates consolidation and must not be reused. Focused tests passed 7/7 and review cleared the source handoff; **no native first-keystroke evidence exists yet**. See the [receipt](VALIDATION_LOG.md#priority-zero-native-activation-and-plugin-focus) and [native blockers](BLOCKERS.md).
2. **G07/G11 File Operations Center Pop Out.** On the same rehashed artifact, run the paired Windows replay with disposable profiles. Verify hidden-root staging, exact source path, singleton reuse, rollback, modal/picker ownership, and close/reopen; confirm only the intended draft is staged and no transfer begins. Focused Nextest passed 13/13 (`6637df08-a9cc-4368-8885-ec5ec46fbd1e`); paired direct preflight reached Duplicate Review without transfer. Pop Out/Dock and remaining native gates remain pending. See the [preflight receipt](VALIDATION_LOG.md#paired-file-operations-direct-preflight-2026-12-19). See [File Operations Center criteria](gui/file-operations-center.md), the prior [read-only Duplicate receipt](VALIDATION_LOG.md#p210-file-operations-read-only-duplicate-review), and [paired evidence folder](evidence/visual/file-operations-center/README.md).
3. **Completed source slice — P1.08/G19 saved Program transfer/conversion.** Choose Launcher Action now transfers the saved Program and explicit conversion into the checked typed Run Program draft, preserving untouched parsed argument boundaries and working directory and rejecting stale/retired requests. The focused hosted tests exercised actual editor fields and shared transfer receipts; fast-dev Nextest passed 14/14, and independent review completed. No Program was executed. This is implementation and focused-test evidence only: native Apply/Cancel, rehosted argument input, stale-callback replay, matched visual comparison and acceptance remain pending. See the [validation receipt](VALIDATION_LOG.md#g19-saved-program-transfer-and-explicit-conversion), [picker contract](gui/mkmacro-launcher-picker.md) and [Action Editor contract](gui/mkmacro-action-editor.md).
4. **Completed source slice — P0.09/G12 QUICK-NOTES-03 compact Browse Todo wrapping.** The compact Browse Todo menu wrap correction has worker-reported default-profile Nextest evidence: 8/8 across the supplied focused filters, with no run ID supplied. The coordinator's initial fast-dev attempt failed during compilation before the fix. No native acceptance is claimed. Compact readability/accessibility, Escape and focus-return, checked dispatch replay, and long-label clipping remain open. See the [validation receipt](VALIDATION_LOG.md#p009g12-quick-notes-03-compact-browse-todo-wrap).
5. **Completed source slice — P0.09/G12 Note Editor Find.** The parsed Find path covers only the first parsed paragraph, including soft and hard breaks; later blocks retain the existing fallback. Worker-verified focused tests passed 5/5 in the app and 3/3 in the isolated vendor run. Independent re-review is pending and no native acceptance is claimed. Preserve the ordered P0 and G07/G11 native replay queue above. See the [validation receipt](VALIDATION_LOG.md#p009g12-note-editor-find-first-paragraph).
6. **Completed source slice — G15 Calculation Pad Reference selector-only local palette.** Focused fast-dev verification passed 5/5 in the binary run and the library baseline passed 1/1; review reported no production findings. This is implementation and focused-test evidence only. Matched native visuals at compact and 1516 × 937 sizes, native keyboard reachability, and accessibility state remain pending; hosted forced-focus coverage does not establish them. Preserve the ordered P0 and G07/G11 native replay queue above. See the [validation receipt](VALIDATION_LOG.md#g15-calculation-pad-reference-selector-only-local-palette) and [Reference criteria](gui/calculation-pad-reference.md).
7. **Implemented source slice — P0.09/G05+G12 GPUI Notes Reload.** GPUI admits the stock Notes Reload command through its typed handler; queued work is revoked on focus loss or native deactivation, and a dirty draft is kept while refresh is deferred. Worker-reported focused coverage is 12/12 plus isolated focus 1/1, independent re-review is clear, and the locked release launcher build passed. Native Notes Reload replay remains pending. Preserve the ordered P0 and G07/G11 native replay queue above. See the [validation receipt](VALIDATION_LOG.md#p009g05g12-gpui-notes-reload).
8. **Continue independent work.** The user lifted the stop checkpoint. Preserve the ordered P0 and G07/G11 native replay queue and keep Notes Reload native replay pending.

## Remaining acceptance and evidence

<a id="mux-migration-checkpoint"></a>
Historical MUX continuation details are in the [archived status](archive/STATUS-2026-12-17.md).

- The original G00–G26 product scope and [final acceptance](FINAL_ACCEPTANCE.md) remain unfinished. Keep implementation, focused tests, native runtime, visual, accessibility, compatibility/lifecycle, and full acceptance distinct; never promote a partial or unverified route to accepted.
- Preserve all feature-specific gaps and priorities in the [parity matrix](PARITY_MATRIX.md), the separate [maturity](PLUGIN_MATURITY_REGISTER.md), [daily-driver readiness](DAILY_DRIVER_READINESS.md), and [goal/dependency](GOAL_REGISTER.md) registers, and the actionable [blocker list](BLOCKERS.md). That list is not exhaustive for all criteria: retrieve the relevant matrix row and receipt for each assigned package. In particular, hardware Num Lock, physical F2/mixed DPI, physical gesture release, isolated-clipboard workflows, and remaining G19 playback/authoring routes remain open where their records say so.
- [CHECKPOINTS.md](CHECKPOINTS.md) and [VALIDATION_LOG.md](VALIDATION_LOG.md) retain their existing paths and full historical contents. Use [EVIDENCE_INDEX.md](EVIDENCE_INDEX.md) for targeted heading/`rg` lookup; do not treat the archived status as a current gate register.
- For native runs, use disposable profiles and data, unset both Paste Sequences test shortcuts, record geometry/DPI/theme and artifact identity, and close only processes owned by the replay. Follow the [commit/push procedure](EXECUTION.md#verification-and-checkpoints) after implementation.

## Batch Rename rules checkpoint

Prior checkpoint `d8b01d2b1` was pushed and verified on GitLab. The egui File Search fixture now uses a 1600 × 1800 viewport to expose the Include field while preserving focus assertions. Targeted standard-stack Nextest passed 1/1.

GPUI Batch Rename now supports all seven stock typed rules, ordered Add/Remove/Move and editing, bounded padding and case toggling with stable identity. Changes invalidate preview; preview uses the shared read-only engine. Independent re-review cleared the slice and focused Nextest passed 57/57. See the [verification receipt](VALIDATION_LOG.md#batch-rename-rules-and-file-search-fixture). Native verification remains pending. Guarded Apply/Undo is the next candidate. Preserve the ordered native activation and FileOps gates.

## Batch Rename hosting and Note Find checkpoint

Batch Rename retains its view, draft and journal through checked host transfers. Picker and confirmation ownership block transfer. Native close requests Dock. Host errors are visible and scan tickets retain identity. Review cleared the implementation. Note Find now highlights and reveals exact later rendered ranges, preserving task and folded fallback behavior. Hosted Unicode, CRLF and repeated-text tests passed. See [verification](VALIDATION_LOG.md#batch-rename-hosting-and-note-find). Native replay and visual acceptance remain pending.

## Batch Rename native replay

Checked Pop Out and Dock now preserve the retained view and use mount-aware deferred focus. The initial native replay exposed a RootWindow update panic and the guarded replay exposed a missing root focus dispatch. Both fixes were reviewed. The final stable build and hosted transfer test passed. Paired disposable replay verified distinct GPUI native hosting and return of the Suffix rule row after Dock. Exact suffix text and broader visual and transaction gates remain unverified. See [native verification](VALIDATION_LOG.md#batch-rename-native-replay). Preserve the foundational activation and FileOps queue.

## Direct pinned Bookmarks and task label checkpoint

GitLab matched `fc2ef35c7` before these changes. Dashboard pinned results now offer installed, enabled Bookmarks with retained atomic page identity, exact unique persisted row checks and checked HTTP(S) association dispatch. Fill Query remains independent of launch authority. Note task labels preserve the visible alias for empty-target wiki markup, including Unicode source ranges. Independent reviews cleared both changes.

Focused verification and corrections are recorded in [VALIDATION_LOG](VALIDATION_LOG.md#pinned-bookmarks-and-task-label-verification). Native interaction and visual acceptance remain pending. Continue the priority-ordered source work and preserve the P0 activation and FileOps native queue.
## Guarded replacement and Downloads mutations

Base `b2543a530`. Search/Replace retains the app-owned executor and journal, freezes reviewed candidates with mount and revision checks, and exposes progress, cancellation, Restore and Recovery. Returned receipts survive older or failed journal reloads. Interrupted Applying and Restoring receipts remain eligible for checked recovery.

Downloads Triage now supports canonical review marks and guarded single-entry rename. Mutation cancellation and busy-state receipt checks protect Inspect and ZIP. Native verification, successful Downloads rename through the UI, Recycle and full acceptance remain pending. See the [verification receipt](VALIDATION_LOG.md#guarded-replacement-and-downloads-mutations).

## Downloads Recycle and Hot Folder enablement

Base `694149e87` matched GitLab. Downloads shares exact multi-selection across review and Recycle, with singleton rename/inspect. Recycle uses paged confirmation, checked native ownership and the cancellable shared adapter. Review refresh restores only unchanged selected snapshots. Hot Folder now owns the shared runtime, supports checked Enable/Disable, reconciles persisted reloads and tracks request acknowledgements through completion or unavailable outcome. Native Rename/Copy/Move capability is supported. External automation and pause/resume command routing remain open.

Focused Hot Folder verification passed 65/65 after correction. Reviews cleared. Native interaction, actual Recycle and visual acceptance remain pending. See [verification](VALIDATION_LOG.md#downloads-recycle-and-hot-folder-enablement).

## Radial R2 bridge and nested condition pickers

G20 connects GPUI preparation and dispatch to shared binding resolution and checked action handoffs. KeepOpen ownership and restart admission are fenced. Applications and eligible launcher results supply dynamic rows. Other dynamic sources, automatic ExecuteFirst, Designer and native acceptance remain pending.

G19 connects nested condition region, window, point and color pickers with exact leaf and editor ownership. Nested image import and capture remain pending. Static reviews cleared after corrections. Focused Nextest passed 149/149. Native, visual and formal acceptance remain pending. [Receipt](VALIDATION_LOG.md#radial-r2-bridge-and-nested-condition-pickers)

## Nested image assets and radial source projection

G19 now routes nested image import and capture through managed asset persistence and collision handling. The exact nested target and outer editor receipt remain fenced through completion. Static review corrected the top-level filename exception for nested offers.

G20 projects retained dynamic catalogs including dashboard status rows. Clipboard and window rows carry paired source identities and revisions. Window, clipboard, macro, note and snippet dispatch still require checked owner handoffs. Automatic query execution and Designer remain pending. Static re-review cleared the paired snapshot correction. Focused Nextest passed 60/60 after a test compilation correction. Native, visual and formal acceptance remain pending. [Receipt](VALIDATION_LOG.md#nested-image-assets-and-radial-source-projection)

## Radial checked dispatch and Designer foundation

G20 adds checked window switching, clipboard copying and plain or automatic snippet copying using original invocation foreground identity, source receipts and shared completion bookkeeping. The retained Designer opens through Edit and Skins and uses the shared authoring session, stable-ID editing, guarded deletion and persistence. Static re-review cleared dispatch identity, completion and stale property buffer findings. Focused verification is recorded in the validation log. Prompted snippets, macro and note dispatch, ExecuteFirst, full skin/resource and action selection, native preview, visual and formal acceptance remain pending.
Focused Nextest passed 205/205 after correcting Designer rename_menu argument and view.update return types. Native acceptance remains pending. [Receipt](VALIDATION_LOG.md#radial-designer-and-checked-dispatch)

## Skin authoring and automatic query resolution

G20 shares skin editing operations with the legacy editor. GPUI supports skin creation, duplication, guarded deletion, assignment, inherited style editing and managed asset import. Picker ownership guards closure and commit. Static review cleared parent-style resolution and picker lifetime findings.

ExecuteFirst resolves terminal local and stateless web searches while preserving ordinary launcher state. It freezes the first result and revalidates its identity. Default queries can fall back to manual search until retained and asynchronous provider adapters are implemented. Package workflows, audio, preview, prompted snippets, macro and note dispatch remain open. Focused verification is recorded in the validation log. Native, visual and formal acceptance remain pending.

Focused Nextest passed 277/277 after compilation corrections. [Receipt](VALIDATION_LOG.md#radial-skin-authoring-and-terminal-query-resolution) records the command and results. Native, visual and formal acceptance remain pending.

## G20 package workflows and retained query checkpoint

The GPUI Designer exposes checked package and legacy import previews, reviewed create-new and backup-confirmed replacement, persisted menu/skin export, and explicit sound audition with stop and lifecycle cleanup. Preview and export delivery bind to the current session, selection, generation and baseline. Import preview does not publish changes.

ExecuteFirst uses retained provider projections and foreground publication gates where owner receipts are available. History uses an isolated checked projection. Stateful terminal owners requiring their own receipts still fall back to manual search. Focused verification is running; no new test receipt or acceptance decision is recorded. Prompted snippet, macro and note dispatch, embedded/native preview, native and visual evidence, and formal acceptance remain pending. See the [Designer](gui/radial-designer.md), [runtime](gui/radial-runtime.md) and [G20](goals/G20-radial-interfaces.md) records.

G20 verification update — initial broad run passed 210/214 with four fixture failures. Reviewed corrections passed the four-test focused rerun 4/4. The broad filter was not rerun. See the [actual receipts](VALIDATION_LOG.md#radial-package-and-retained-query-verification). Remaining gates are unchanged.

G20 committed broad rerun passed 214/214 on clean `914fb37381318d446cd13109e03372310b5c80e4`. The prior broad rerun gap is closed. See [verification receipts](VALIDATION_LOG.md#radial-package-and-retained-query-verification). Native, visual and formal acceptance and the remaining implementation gates are pending.

G20 draft preview and checked macro/note dispatch passed 357/357 focused tests with elevated filesystem access. The initial run exposed a Note Editor test stack overflow and a sandbox PDF rename error. The test-only fixture was boxed and the PDF test passed outside the sandbox without source changes. [Receipt](VALIDATION_LOG.md#radial-draft-preview-and-saved-actions). Interactive embedded preview, prompted snippets, remaining asynchronous owners, native and visual evidence, and formal acceptance remain pending.

## G20 File Search and Designer bulk editing checkpoint

File Search now uses an isolated terminal projection with the stock typed classifier and canonical root. Provider ordering and filters are preserved. Checked popup and reveal handoffs require actual admission, with modal, focus, native scope, rehost, picker, restart and epoch guards through asynchronous validation. Settings acknowledgement invalidates the receipt.

Designer tree and search retain stable IDs. Canvas and tree modifier selection tracks primary and member identity. Scoped bulk edits apply label, style and policies atomically, including managed media, mixed values, reset and blockers.

Independent review cleared the changes. Focused verification passed 718/718 with expanded access after earlier failures and test-only fixture corrections. See the [verification receipt](VALIDATION_LOG.md#radial-file-search-and-bulk-verification). Native, visual and formal acceptance remain pending, as do Calculator and other query owners. Coordinator acceptance remains pending.

## G20 Calculator and cell input authoring checkpoint

Calculator projects read-only scalar results and exact stock history. Scalar activation defers one stock append before checked copy in both save-on-enter modes. Saved history is copy-only with exact index and entry revalidation. Settings epoch, invocation, catalog and restart guard authority. Designer cell shortcuts and hotstrings support add, edit and remove with stable IDs and scope, gesture and case validation. Guarded modals retain selection, generation and ownership; edits validate atomically and support undo and explicit Save without live registration.

Reviews cleared corrections. Focused verification passed 212/212. Native clipboard, modal and focus behavior, visual evidence and formal acceptance remain pending, as do relationship, Todo, remaining providers and appearance gallery/source gates. [G20](goals/G20-radial-interfaces.md) · [Verification](VALIDATION_LOG.md#radial-calculator-and-cell-input-authoring)

## G20 Timer queries and Designer work area

Timer pause/resume results retain the exact session occurrence and operation through checked mutation and completion. Designer presentation preferences restore checked native geometry and preserve pane, section, mode and preview transforms independently of authored changes. Hidden gallery resources suspend demand. Failed settings writes retain dirty state with bounded retries.

Independent reviews cleared corrections. Focused Nextest passed 186/186. Native geometry, interaction, visual and formal acceptance remain pending. Missing, Temporary files and other remaining providers require source work. [Receipt](VALIDATION_LOG.md#radial-timer-and-designer-work-area)

## Radial Missing Items

G20 projects Missing Items asynchronously and opens the existing editor only for uniquely bound custom saved actions. Expired or absent authority rejects dispatch before generic execution. Focused verification passed 70/70 after compilation corrections. Live expiry, native editor admission, visual and formal acceptance remain pending. Temporary Files and explicit Designer action testing remain open. [G20](goals/G20-radial-interfaces.md) · [Verification](VALIDATION_LOG.md#radial-missing-items)

## Temporary Files and Browser Tabs settings

G20 adds checked radial Temporary Files projection and execution, including the existing clear review. G24-C wires Browser Tabs settings through scoped persistence and canonical live configuration adoption. Combined focused verification passed 238/238 with expanded access. Native modal, effect/history, Browser switching and live UI, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#temporary-files-and-browser-tabs-settings)


## Designer Test and gesture ordering

G20 supports explicit testing of target-free Query Set with the launcher visible, HashOpen and Help. Rendered receipts bind session, generation, selection, candidate and picker for single-use dispatch. Draft state remains unchanged. ExecuteFirst, contextual, destructive and hidden-launcher tests remain open.

G21 adds checked adjacent binding moves with full entry and selected-slot preservation. Up and Down controls respect current mount, dirty and busy guards. Native interaction and failed persistence remain unverified. Focused Nextest passed 204/204. [Verification](VALIDATION_LOG.md#designer-test-and-gesture-ordering)

## Designer query and Stopwatch checkpoint

G20 adds guarded Designer query reveal and immediate utility first-result testing. G23-B adds Stopwatch dashboard rows, checked controls and properties. Combined focused verification passed 367/367. Async query providers, contextual/destructive tests, native controls, visual and formal acceptance remain pending. See [receipt](VALIDATION_LOG.md#designer-query-and-dashboard-stopwatch).

## Designer Windows and Dashboard Todo Focus

G20 projects exact Windows identities and checks switch and close through native ownership and existing Cancel-first confirmation. Direct dispatch rechecks source, destination, modal and visibility authority after projection. Empty results retain the existing fallback. Existing native fake tests cover scoped behavior without establishing native acceptance.

G23 Todo Focus preserves stock normalized selection and legacy configuration, checked shared Toggle/Open with query overrides, typed sparse Properties and action feedback. Source reviews cleared corrections. Focused Nextest passed 348/348 after two missing test imports were corrected. [Receipt](VALIDATION_LOG.md#designer-windows-and-dashboard-todo-focus). Other G20 routes and native, visual and formal acceptance remain pending. Coordinator acceptance remains pending.

## Designer Temporary Files and Dashboard session volume

G20 checks Temporary Files through isolated projection and exact checked dispatch, preserving Clear confirmation. Strict scans reject uncertain matching entries while legacy scans retain their behavior. Creation, removal and alias changes remain pending.

G23 adds checked per-session level and mute controls using endpoint, session instance and process birth identity. Unavailable rows are isolated, duplicate and expired identities reject writes, and one-shot writes verify readback. Mute-active, slider interaction, native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#designer-temporary-files-and-dashboard-session-volume)

## Indexed gesture and Mute Active checkpoint

P0.18 indexed Query+Execute and G23 Mute Active passed 87 focused tests. Indexed execution binds the first actual external command to current index authority. Mute Active checks the actual foreground process and unique audio session. Ordinary clicks focus the launcher, so the action is unavailable without a unique launcher session. Physical gesture, native audio and slider acceptance remain pending. [Verification](VALIDATION_LOG.md#indexed-gesture-and-mute-active)

## Saved gesture associations and Volume sliders

P0.18 Gesture Query+Execute supports checked saved shortcuts, HTTP(S) URLs, documents and folders. G23 Volume sliders keep changes in a local draft and submit one checked write on release. Canceled slider entities are retired to reject late drag events. Focused verification passed 89/89. Native pointer, keyboard, accessibility and physical gesture acceptance remain pending. [Verification](VALIDATION_LOG.md#saved-gesture-associations-and-volume-sliders)

## MultiManager membership and direct gesture associations

P0.14 adds checked MultiManager membership with exact ID comparison, checked persistence and hotkey generation changes. Pending transitions retire startup reconnect and refuse busy editors. Startup reconnect runs once per startup, including when a membership change is canceled.

P0.18 adds checked direct Execute for shortcuts, HTTP(S) URLs, documents and folders. Launch admission retains the current foreground and release authority, original arguments and existing checked launch owners. Authoring rejects unsupported shortcut arguments.

Focused Nextest passed 538/538. Physical gesture, hotkey, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#multimanager-membership-and-direct-gesture-associations)

## Mouse Gestures membership and Designer Timer/Stopwatch

P0.14 checked Mouse Gestures membership uses an independent admission ticket to fence stale releases and watcher publication. The retained owner supports reversible off-thread reconciliation. Capture failures fence admission and an unavailable owner refuses membership changes. Native hook lifecycle and physical replay remain pending.

G20 adds checked Timer cancel/remove with exact kind, generation and paused state under the owner lock. Stopwatch uses isolated stock rows and guarded distinct operations. Timer list/show cannot select the exact requested row in the existing workspace and remains unsupported. Native, visual, integration acceptance and formal gates remain pending.

Focused Nextest db064b49-2039-4746-94fc-3f5b7d3837d8 passed 344 tests, with 11,366 skipped across three binaries. Build 53.09s, tests 24.062s, exit 0. Log gpui-gesture-membership-designer-timer-stopwatch-verification-final.log. Earlier compilation required a TimerKind test import and the atomic operation was updated to try_update. The unsupported bare mg test fixture was corrected to mg edit and independently reviewed.

## G22 live Pinboard and coordinate commands

Focused elevated Nextest passed 701 tests. Shared live pin ownership, frame leases, wake, selection exclusion, first-frame staging, restore and drain, pause/resume and exports are implemented. Stock coordinate commands share the controller and guard worker authority and clipboard publication after restoration. Capture exclusion and cancellation are covered in focused tests. Hidden and native input, overlay, visual and formal acceptance remain pending. Coordinator review and acceptance are pending. [Verification](VALIDATION_LOG.md#live-pinboard-and-coordinate-commands)

## G06/G24 Hotkey Directory and specialized settings

The source checkpoint adds a shared directory view and a standalone GPUI directory with checked Main Settings launcher navigation. Other owner publications, editor destinations and docking remain pending. Virtual Desktop settings preserve legacy rule identity and opaque fields. The live rule runtime remains pending. Network settings adopt the complete canonical effective pair after checked save. Native acceptance remains pending, with stable executable PID 28184 still present. Coordinator acceptance remains pending. [Verification](VALIDATION_LOG.md#hotkey-directory-and-specialized-settings)

## G24 directory projection and Virtual Desktop runtime

Shared directory projection preserves egui evidence and reservations. GPUI broader publication and destination routing remain pending. The retained Virtual Desktop runtime reconciles canonical settings on startup, membership changes, saves and reloads, and retires on disable and shutdown. Native acceptance remains pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#directory-projection-and-virtual-desktop-runtime)

## G24 directory publications and destinations

Source now connects checked directory publication and editor routing, including sequence receipt path normalization. Native, visual and formal acceptance remain pending. Macro, radial and Screen Draw registration evidence, missing authoring controls and utility docking remain open. Stable executable PID 28184 remains present. [Verification](VALIDATION_LOG.md#directory-publications-and-destinations)

## G06/G24 hosted directory and authoring

Hotkey Directory retains dock and popout lifecycle. Checked authoring covers Main Quit, Help, RecordingStop, macro playback hotkeys and radial triggers. Actual macro, radial and Screen Draw registration receipts and live radial document reconciliation remain open. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#hosted-directory-and-authoring)

## G24 live radial, macro and Screen Draw receipts

GPUI retains radial store and observer handoff, instance-owned macro playback and recorder receipts, and Screen Draw global route lifecycle. Directory acceptance checks live observer health and exact document, action, chord and generation. Package replacement, audition, gallery and live preview transport remain pending. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#live-radial-macro-and-screen-draw-receipts)

## G20/G18 radial package and explicit macro parameters

Radial package publication uses fenced replacement and managed audition. Explicit macro Run and Debug support typed parameter binding. Live preview transport for the legacy GPUI action and global macro prompting remain open. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#radial-package-and-explicit-macro-parameters)

## G18/G24 global macro prompt and gesture origin

The checked macro broker owns typed prompts and verifies native foreground handback, route and target. Gesture capture records origin and visibility at press and release. Top-level outputs remain unsupported. Integration testing awaits stable executable unlock. Physical release, native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#global-macro-prompt-and-gesture-origin)

## G23 dashboard Calendar, History and Quick Tools

Calendar checked Run covers plain Open and other intents fill the query. History checks exact snapshot and unique canonical saved target. Quick Tools checks synchronous first-row activation for supported sources. Async and Omni remain pending, alongside native, visual and formal acceptance. Stable executable PID 28184 remains present. [Verification](VALIDATION_LOG.md#dashboard-calendar-history-and-quick-tools)

## G19/G21 macro packages and gesture sources

Macro package and template workflows use checked review and application. Gesture list sources use the shared read-only resolver and checked concrete execution. Process async ownership and native, visual and formal acceptance remain pending. Stable executable PID 28184 remains present. [Verification](VALIDATION_LOG.md#macro-packages-and-gesture-sources)

## G16/G17 date arithmetic and visual diagram authoring

Date modes retain typed anchors and frozen now across remount. Visual diagram authoring supports basic creation, drag and file operations. Schedule Preview and Calendar handoff, advanced diagram editing and native, visual and formal acceptance remain pending. Stable executable PID 28184 remains present. [Verification](VALIDATION_LOG.md#date-arithmetic-and-visual-diagram-authoring)

## G16/G17 schedule preparation and advanced visual editing

Schedule Preview and checked Calendar draft preparation are implemented. Advanced Visual editing adds multiselection, grouping, properties and viewport controls. Deferred Calendar loading, manual routing, layers, presets and images remain open. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#schedule-preparation-and-advanced-visual-editing)

## G18/G11 QR clipboard and Downloads Triage

QR clipboard actions and Downloads Triage Open, Reveal and Compare have checked source paths. Transfer review remains pending. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#qr-clipboard-and-downloads-triage)

## G11/G15 Downloads handoff and calculation comparison

Downloads prepares checked Copy/Move review in the docked File Operations Center. Calc Pad supports inline comparison with frozen context and guarded output. Broader comparison companions and native, visual and formal acceptance remain pending. Stable executable PID 28184 remains present. [Verification](VALIDATION_LOG.md#downloads-handoff-and-calculation-comparison)

## G18/G21 Image Compare paste and Hot Folder summaries

Image Compare supports guarded Paste A/B and original-pixel Wipe. Hot Folder tests provide checked passive capability summaries. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#image-compare-paste-and-hot-folder-summaries)

## G22 Clipboard History and Table Utility Jump

Scoped Jump covers clipboard browsing and Table Utility navigation with ownership and held-key retirement. Native keyboard, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#clipboard-history-and-table-utility-jump)

## G18/G17 password policy and visual image import

Password policy, reveal and protected copy use checked ownership. Diagram Visual imports bounded images with guarded document publication and hydration. Manual connector routes, layers and presets remain open. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#password-policy-and-visual-image-import)

## G20/G21 radial cell media and process search

Radial cell media and checked process search use shared source ownership. Process picker async ownership and legacy LivePreview remain open. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#radial-cell-media-and-process-search)

## G13/G14 Todo clearing and Markdown links

Todo Clear Completed uses checked asynchronous confirmation. Markdown Studio supports explicit safe link activation. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#todo-clearing-and-markdown-links)

## G15/G12 Programmer Inspector and Note Graph

Programmer Inspector supports checked result inspection and editing. Note Graph supports attached View and checked note navigation. Full inspector controls, independent hosts and native, visual and formal acceptance remain pending. Stable executable PID 28184 remains present. [Verification](VALIDATION_LOG.md#programmer-inspector-and-note-graph)

## G13/G06/G24 Shell presets and WezTerm settings

Shell preset editing and WezTerm preferences use checked source and acknowledgement ownership. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#shell-presets-and-wezterm-settings)

## G06/G00/G05 Theme Settings and Media Search

Theme Settings supports checked preview and persistence in the attached section. Media Search supports the four stock actions with checked execution. Cold popout destination handoff remains open. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#theme-settings-and-media-search)

## G05 Timestamp and IP Search

Timestamp conversions and IP search use checked current provider results and one-shot copy. Native Windows, public fetch, live clipboard, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#timestamp-and-ip-search)

## G05/G24 Task Manager and Layout Save/Load

Task Manager uses checked stock launch. Layout named Save/Load and dry run use checked reviewed snapshots. Remove, List and Edit remain pending. Native launch, window placement, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#task-manager-and-layout-save-load)

## G05/G24 Keys Search and Layout management

Keys Search checks original foreground handback and input authority. Layout adds checked List, Remove and Edit. Native input, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#keys-search-and-layout-management)

## G03/G06/G24 Data Health and Virtual Desktop search

Data Backup uses serialized acknowledgement and refresh. Data Folder and Virtual Desktop search use checked current source authority. Virtual Desktop create, close, rename, windows, launch and bind remain open. Native and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#data-health-and-virtual-desktop-search)

## Process Kill and System Search

Stock process and system actions use checked one-shot effect ownership. Native and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#process-kill-and-system-search)

## G12/G15 Note Graph pointer ownership and Programmer Inspector

Note Graph supports guarded window-level dragging. Programmer Inspector adds checked variable bit operations, casts and field ranges. Native visual, focus and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#note-graph-pointer-ownership-and-programmer-inspector)

## G15/G24 Inspector labels and Virtual Desktop windows

Inspector labels use checked JSON import/export. Virtual Desktop supports checked window list, details and move. Create, close, rename, launch and bind remain open. Native and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#inspector-labels-and-virtual-desktop-windows)

## G12/G24 Graph settings and Virtual Desktop mutations

Graph settings use shared layout and persistence. Virtual Desktop adds checked create, close and rename. Launch and bind remain open. Native and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#graph-settings-and-virtual-desktop-mutations)

## G20/G24 Timer sound and Virtual Desktop launch

Timer sound preview and Virtual Desktop launch use checked ownership and receipts. Bind/unbind remains open pending a retained workspace draft owner. Native and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#timer-sound-and-virtual-desktop-launch)

## G24 WorkspaceDraft and G23 session volume

WorkspaceDraft consolidates checked draft operations. Hidden retained ownership and Virtual Desktop bind/unbind remain pending. Volume session UI uses checked shared audio ownership. Native and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#workspace-draft-and-session-volume)

## G18/G24 Image Comparison camera and workspace save

Image Comparison adds a shared viewport camera. WorkspaceDraft owns checked save admission and rebase. Retained hidden ownership, loading, autosave and bind remain pending. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#image-comparison-camera-and-workspace-save)

## G15/G24 Programmer Inspector comparison and retained workspace

Root retains a single workspace draft shared with the attached editor. Hidden load, save, autosave and bind/unbind remain pending. Inspector comparison uses frozen shared context and checked current selection. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#programmer-inspector-comparison-and-retained-workspace)

## G14/G24 Batch Rename tree and workspace scheduler

Batch Rename supports checked directory tree roots. Retained workspace ownership adds background load/save and autosave with guarded exit decisions. Virtual Desktop bind/unbind remains pending. Native and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#batch-rename-tree-and-workspace-scheduler)

## G16/G24 Regex oversized drafts and workspace bindings

Regex preserves oversized drafts with bounded previews. Virtual Desktop binds and unbinds through retained workspace ownership. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#regex-oversized-drafts-and-workspace-bindings)

## G17/G18 DateTime Refresh and Image Comparison docking

DateTime supports explicit reference refresh. Image Comparison retains its session across checked Pop Out and Dock. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#datetime-refresh-and-image-comparison-docking)

## G16/G21 Table Utility docking and Gesture token exchange

Table Utility retains its session across Pop Out and Dock. Gesture token import and export use checked ownership. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#table-utility-docking-and-gesture-token-exchange)

## G16/G15 DateTime rehosting and Sensitivity Create/Remove

Date & Time Studio retains its session through native rehosting and checked Calendar handoff. Sensitivity supports checked Create and Remove. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#datetime-rehosting-and-sensitivity-createremove)

## G15/G23 Chart axis reset and Activity projection

Chart axes reset in the draft. Activity projects all owners with checked navigation and effects. Other owner navigation remains pending. Native and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#chart-axis-reset-and-activity-projection)

## G07/G23 Search recovery and Activity navigation

File Search supports checked Ripgrep fallback recovery. Activity adds guarded owner navigation. Historical closed Folder Compare reopening remains pending. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#search-recovery-and-activity-navigation)

## G08/G23 retained Folder Compare and local Inbox clear

Folder Compare retains its workspace across close and checked remount. Activity can reopen the exact retained Folder comparison by its mount and session receipt. Notification Inbox adds typed local clear actions for the selected source, Windows app or all records, with unique confirmation generations and checked session ownership. The shared Inbox worker reports persistence outcomes. Independent source review cleared corrections. Focused Nextest passed 137/137. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#retained-folder-compare-and-local-inbox-clear)

## G08/G12 Diff rehosting and independent Note Graph

Diff supports checked native Pop Out and Dock with a retained workspace, session and drafts. Rehosting, pickers, folder operations, Activity navigation, Escape and retirement are guarded. Note Graph is an independent attached floating workspace with retained graph state, normalized requests, checked mount and focus, canvas capture retirement and authenticated Escape. Independent source review cleared corrections. Focused Nextest passed 179/179. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#diff-rehosting-and-independent-note-graph)

## G06/G23 cold Theme Settings and Calendar rehosting

Cold Theme Settings follows the remembered popup preference with a typed destination and checked source, entry, focus and visibility through transfer. The acknowledged native host receives Theme, with guarded attached rollback on failure. Calendar supports checked attached and native parent Pop Out and Dock with retained session, prefills, drafts, reveal and close authority. Independent child hosting remains pending. Independent source reviews cleared corrections. Focused Nextest passed 240/240. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#cold-theme-settings-and-calendar-rehosting)

## G23/G24 Calendar child hosting and Virtual Desktop Move Active

Calendar event editor and details use independent child hosts with retained parent agenda ownership, exact child mount and occurrence receipts, guarded draft rebinding, admission and retirement. Virtual Desktop includes stock Move Active and Follow with a captured prior foreground HWND, PID, TID, process birth, visibility revision and one-shot checked movement and follow. Both source reviews cleared corrections. Focused Nextest passed 409/409. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#calendar-child-hosting-and-virtual-desktop-move-active)

## G17/G21/G23 Diagram layers and Gesture Health Add

Diagram adds Add, Back and Forward layer operations through the shared transaction and undo owner, with exact selection and layer revision checks and dirty or drag guards. Gesture Health Add supports attached, existing native and cold remembered popup hosts with typed source and destination receipts, exact activation epoch, queued visibility checks, clean drafts and one-shot name submission. Independent source reviews cleared corrections. Focused Nextest passed 352/352. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#diagram-layers-and-gesture-health-add)

## G17/G23 manual connector routes and Calculator Quick Tools

Diagram manual connector Add, Remove and Reset use the shared route geometry and transaction owner, with exact selection, revision and route checks, cubic and point limits, undo and persistence. Dashboard Quick Tools can await non-Omni Calculator results and activate the exact ranked first current result through the canonical launcher route. Unsupported and empty results remain available for manual Search. Stale receipts and the programmatic query echo cannot execute twice. Both source reviews cleared corrections. Focused Nextest passed 285/285. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#manual-connector-routes-and-calculator-quick-tools)

## G17/G23 connector point dragging and terminal Omni Quick Tools

Diagram connector point dragging uses shared handles and geometry with exact original route, camera, mount, selection and capture checks, including fast release. A validated preview produces one undoable transaction. Quick Tools can activate the current ranked first supported Omni child from an exact complete installed terminal projection, with final association basis revalidation and canonical launcher activation. Provisional arrivals remain pending. Both source reviews cleared corrections. Focused Nextest passed 298/298. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#connector-point-dragging-and-terminal-omni-quick-tools)

## G17/G23 connector endpoint reconnect and cold Omni Quick Tools

Diagram connector endpoint reconnect uses shared target hit testing and rotated anchors with frozen original route, camera, capture and selection. It preserves the other endpoint and route, validates the preview and commits one undoable transaction. Dashboard Quick Tools can accept the exact in-flight Omni app-catalog completion, with checked catalog and result generations, complete unchanged other sources, current association basis and one-shot canonical first-result activation. Unsupported or incomplete rows remain manual. Both source reviews cleared. Focused Nextest passed 302/302. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#connector-endpoint-reconnect-and-cold-omni-quick-tools)

## G17/G20 Diagram resize and rotate, and Designer Temporary Files

Diagram individual and multiselection resize and rotate use shared expanded-selection and pivot geometry, frozen capture and one validated undoable transaction. Radial Designer ExecuteFirst supports Temporary Files New, Remove and Alias through exact listed identities where required, acknowledged visibility and native authority, one-shot worker admission and a separate checked effect claim. Stock Clear confirmation is preserved. Unrelated Process queries no longer block retained radial ranking because the stock Process grammar proves them empty. Both source reviews cleared. Focused Nextest passed 427/427 after correcting the unrelated Process gate. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#diagram-resize-and-rotate-and-designer-temporary-files)

## G17/G23 Mermaid Viewer hosting and asynchronous Window Switch Quick Tools

Mermaid Viewer supports native Pop Out and Dock with retained camera, frame and document, exact parent and child mounts, exclusive host ownership, staged dock focus, and guarded retirement, geometry and quit. Parent rehosting remains restricted while the child is active. Dashboard Quick Tools awaits the exact provisional Window Search request and activates only a current terminal rank-zero Switch row through canonical window activation. Close and unsupported first rows remain manual. Stale receipts and the programmatic echo cannot repeat activation. Both source reviews cleared. Focused Nextest passed 368/368. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#mermaid-viewer-hosting-and-asynchronous-window-switch-quick-tools)

## G17/G23 Visual Viewer and asynchronous File Search Quick Tools

Visual Viewer projects the typed committed shared scene and uses the parent asset cache. Independent read-only Fit, zoom, and pan capture retain the same-document camera. Exact host and revision checks protect the viewer, with stale retirement on replacement. Dashboard Quick Tools accepts the exact single-flight File Search probe and adjacent terminal typed Start or SetMode at rank zero through canonical activation. Stale source receipts and matching programmatic echoes cannot duplicate activation. Both source reviews cleared corrections. Focused Nextest passed 863/863. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#visual-viewer-and-asynchronous-file-search-quick-tools)

## G17/G23 Visual presets and listed Temporary File Quick Tools

Visual presets include primitive filtering, stable selected ID, first-survivor selection, stock 150 square grid and default layer through the shared undo, persistence and projection owner. Dashboard Quick Tools accepts the exact single-flight complete Temporary File scan and current rank-zero actual listed Open receipt through canonical checked native activation and history. Ordinary best-effort Search and strict Designer scanning are preserved. Stale receipts and matching programmatic echoes cannot repeat activation. Both source reviews cleared. Focused Nextest passed 406/406. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#visual-presets-and-listed-temporary-file-quick-tools)

## G17/G23 Visual canvas clipboard and terminal Process Switch Quick Tools

Visual canvas Select All, Copy, Cut, Paste and Delete use the shared scene fragment and transaction owner. Exact document, mount, native foreground, revision, selection and focus checks protect the shortcuts, with write-before-delete Cut and matching-text repeated paste offsets. Dashboard Quick Tools activates only the current rank-zero checked Process Switch from an exact fresh, complete installed projection with known identities, through canonical activation and history. Cold or refreshing process sources remain manual, as do Kill, unsupported and ambiguous rows. Focused Nextest passed 305/305. Native, visual and formal acceptance remain pending with stable executable PID 28184 still locked. [Verification](VALIDATION_LOG.md#visual-canvas-clipboard-and-terminal-process-switch-quick-tools)

## G17/G22 Visual alignment and distribution, and live Screenshot Pins list

Visual alignment and distribution use shared expanded-group and rotated-bound geometry with current selection and revision checks and one undoable transaction. Horizontal and vertical distribution require three selection roots. Screenshot Pins live rows show stock status and a single Pause or Resume control, using exact list and pin mounts, rendered status, foreground and admission checks. Terminal and unavailable native controls are disabled. Current live-list updates use the existing child wake. Focused Nextest passed 313/313. Actual desktop, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#visual-alignment-and-distribution-and-live-screenshot-pins-list)

## P0.14/G24 Processes membership and G23 Favorite Snippets

Processes Enabled uses the exact installed provider identity and checked membership writer. Pending membership excludes Process Search, wakes and Quick Tools; retirement at admission and settlement revokes prior process birth and epoch authority. Re-enabling reuses the existing owner and projects fresh Search. Favorite Snippets retains stock filtering, count, ordering and duplicate occurrence identity, with checked named Snippet Run, literal Clipboard SetText and manual Query Set routes. Unsupported or malformed favorites remain displayed with disabled actions. Focused Nextest passed 579/579 after correction of an existing frequent-document test fixture. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#processes-membership-and-favorite-snippets)

## P0.14/P1.16 Calculator membership and G23 Gesture Cheat Sheet and Recent cards

Calculator Enabled uses the exact retained provider and checked membership writer. Effective pending membership fences initial, queued and terminal Search; retirement clears queued/history and Quick Tools authority while the one active lane drains. A previously accepted history append still completes, and re-enable issues a fresh membership revision. Calculation Pad and DropCalc remain independent. Gesture Cheat Sheet and Recent cards project stock ordering, filtering, token and binding labels, and open the checked exact gesture or binding in the retained editor. Ambiguous or stale targets are disabled or rejected. Cheat Sheet toggle remains pending. Focused Nextest passed 557/557. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#calculator-membership-and-gesture-cheat-sheet-and-recent-cards)

## P0.14/P1.06 Window Search membership and G23 Gesture Cheat Sheet checkbox

Window Search Enabled uses the exact retained Windows provider and checked membership writer. Effective membership excludes pending and disabled Window Search, including asynchronous publication, Switch, Close, action-sheet and radial query routes. Admission and settlement retire exact Search and Quick Tools receipts and Search-only deferred wakes. The shared discovery catalog and separate Virtual Desktop deferred wakes remain available to the other owners. Gesture Cheat Sheet checkbox uses the existing checked Gesture Editor mutation owner, exact source and rendered old gesture identity, one-shot admission and checked readback, with stale or ambiguous targets refused. Focused Nextest passed 685/685. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#window-search-membership-and-gesture-cheat-sheet-checkbox)

## P0.14/P1.03 Browser Tabs membership and G23 distinct Notes Recent card

Browser Tabs Enabled uses checked membership persistence and retained Search ownership. Pending exclusion retires the Search session, review and independent Dashboard caches and leases, while in-flight checked handoffs are allowed to drain before admission. Disabled and hidden cards do not create or poll discovery caches. Re-enable admits fresh work when visible. Notes Recent now projects its distinct stock card using the shared watched note owner, stock count, snippet and tag flags, and exact unique note and row receipts. Checked panel opening uses stock HistoryPolicy::Skip. Focused Nextest passed 683/683 after correcting recursive test attributes. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#browser-tabs-membership-and-distinct-notes-recent)

## P0.14 Network membership and G23 Scratchpad

Network Enabled uses the exact retained provider and checked membership writer. Pending exclusion retires sampling tickets, rows and timer authority while preserving the single watcher. Settings adoption is passive, and re-enable issues a fresh visible query ticket. Scratchpad now uses retained text drafts, checked storage-path and file-baseline CAS, one background lane, hidden debounced saves, IME-safe input, undo and checked copy. Failed or retired drafts remain available through exact retry, copy and reviewed discard recovery. Dashboard Editor exposes checked typed storage path, refresh mode, refresh and throttle interval, save debounce and Reset. Focused Nextest passed 570/570 after correcting a test-only NetUnit reference. Native, visual and formal acceptance remain pending with stable executable PID 28184 present. [Verification](VALIDATION_LOG.md#network-membership-and-scratchpad)

## Diff membership and Dashboard Process Kill

P0.14 Diff membership fences the opener and radial publication while retaining historical Activity folder navigation through its workspace receipt. Live or busy Diff surfaces block membership changes.

G23 Dashboard Process Kill uses exact process birth and checked native owner gates, with shared successful history settlement. No native termination was exercised. Focused verification passed 957/957. Native PID28184 still holds the stable executable. Native and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#diff-membership-and-dashboard-process-kill)

## P0.09/P0.14 Notes membership and G23 Window List

Notes Enabled uses the exact installed provider and checked membership CAS. Live or busy note surfaces, pending opens and writes, and dirty or busy Notes settings block changes. Transition fencing retires stale open and removal authority while retaining drafts, the shared watcher and independent Omni inclusion.

Window List uses checked exact-identity Switch through the shared native owner. Close remains disabled pending its separate checked action path. Focused default-stack Nextest passed 847/847 after correcting two existing egui test fixtures. Native PID 28184 still holds the stable executable. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#notes-membership-and-window-list)

## G23 Window Close and Notes Graph

Window List Close now uses the shared checked WM_CLOSE post for the exact current native window. No process termination or native close was exercised. Notes Graph shares the watched note snapshot and graph engine, retaining surviving layout physics across source and display-limit changes. Exact unique note links use checked Dashboard opening. Focused Nextest passed 665/665. Native PID 28184 remains present. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#window-close-and-notes-graph)

## Shell membership and System Actions

P0.14 Shell Enabled uses the checked writer and retains the exact editor modal and worker drain lease. G23 System Actions uses per-slot stock settings and checked one-shot typed effects. Successful settlement retains the launcher query and records history. Verification passed 707/707 with fake effects. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#shell-membership-and-system-actions)

## Task Manager membership and Layouts Restore

P0.14 Task Manager Enabled fences direct Search and retires old launch authority across transitions. G23 Layouts uses shared read, health and checked Restore admission. Focused verification passed 905/905. Layout configuration and metadata, Dry Run, Edit, rename, import/export and autosave remain pending. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#task-manager-membership-and-layouts-restore)

## IP membership and Layouts CRUD

P0.14 IP Enabled fences direct sampling and copy authority across transitions while retaining the shared cache. G23 Layouts adds checked rename, duplicate, update and revert with retained drafts. Focused verification passed 696/696. Delete, import/export, autosave, Dry Run, Edit and native checks remain pending. Native PID28184 remains active. Visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#ip-membership-and-layouts-crud)

## Timestamp membership and Layouts auxiliary actions

P0.14 Timestamp Enabled retires direct provider copy authority across transitions. G23 Layouts adds checked Delete, Dry Run and Edit. Dry Run produces a report without restoring windows. Focused verification passed 916/916. Import/export and autosave remain pending. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#timestamp-membership-and-layouts-auxiliary-actions)

## Notification Inbox membership and Layouts file actions

P0.14 Notification Inbox Enabled retires direct open authority and blocks changes while the view or accepted writes remain live. Shared timer recording remains independent. G23 Layouts adds typed import/export and autosave with retained drafts and checked file publication. Focused verification passed 699/699. Native picker and application evidence remain pending. Native PID28184 remains active. Visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#notification-inbox-membership-and-layouts-file-actions)

## Layout membership and Plugin Home Search

P0.14 Layout Enabled retires direct Search mounts and queued authority while preserving the independent Dashboard Layouts owner. G23 Plugin Home adds retained pure Search and an exact filtered installed chooser. Typed Query Set is the supported delivery. Cold or stateful providers and other effects remain unsupported. Focused verification passed 695/695 after a fixture correction. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#layout-membership-and-plugin-home-search)

## Paste Sequences membership and Gesture Omni Launch

P0.14 checked Paste Sequences Enabled reserves the existing playback route owner and settles the settings change with exact route acknowledgement and guarded rollback. Uncertain outcomes remain fenced. Stock omitted controls remain omitted, and re-enable adopts a fresh saved catalog.

Gesture Omni Launch supports guarded rank-zero App, Folder and Bookmark delivery with terminal settlement. Note, Todo, Calendar and other effects remain pending. Focused verification passed 408/408 after a test import correction. No real hook was exercised. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#paste-sequences-membership-and-gesture-omni-launch)

## MkMacro membership and Gesture Omni Note and Calendar

P0.14 MkMacro Enabled reserves the macro-only route and checks installation and settings acknowledgement. Definite failures restore the prior route and membership. Uncertain outcomes remain fenced. Cold enable initializes the exact retained runtime, and ordinary macro routes wait for any pending membership transaction.

Gesture Omni Launch adds guarded Note and Calendar delivery through current terminal settlement and rehost checks. Todo Done remains pending. Focused verification passed 2022/2022 after compile corrections. No real native effects were exercised. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#mkmacro-membership-and-gesture-omni-note-and-calendar)

## Missing membership and Gesture Omni Todo Done

P0.14 checked Missing Enabled retires direct projection, wake and frontend authority on admission and settlement. Independent radial and Designer scans bind the same membership epoch. Old rows and queued prefill cannot revive after re-enable. Existing open drafts remain independent, and diagnostics cannot execute.

P0.15 Gesture Omni Todo Done uses the original rank-zero result and checked self-publication and terminal settlement. Successful history is retained. Focused verification passed 357/357 using fakes and disposable data. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#missing-membership-and-gesture-omni-todo-done)

## Visual minimaps and direct Gesture associations

G17 Visual minimaps use independent clipped cameras without changing document dirtiness or undo history.

P0.18 Gesture Query ExecuteFirst covers exact rank-zero direct Folder, Bookmark and Web results. Source, settings, release, visibility and one-shot launch authority guard execution and terminal presentation. Focused verification passed 414/414 after compile corrections. No native launch or visual evidence was collected. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#visual-minimaps-and-direct-gesture-associations)

## Diagram authoring templates and Gesture Clipboard Modify

G17 template Save As binds the exact mode, mount, source and dirty draft, including linked state and active pointer and IME ownership.

P0.18/P0.07 Gesture Clipboard Modify admits complete ad hoc, named template and saved pipeline executions through the shared stamped writer. The original Gesture receipt guards one-shot admission and terminal presentation. Prior Undo survives a rejected write. Focused verification passed 622/622 using fakes. Native PID28184 remains active. Native, visual and formal acceptance remain pending. [Verification](VALIDATION_LOG.md#diagram-authoring-templates-and-gesture-clipboard-modify) [Verification](VALIDATION_LOG.md#utility-window-sizes-settings) [Verification](VALIDATION_LOG.md#clipboard-modify-and-calendar-native-reset-routing) [Verification](VALIDATION_LOG.md#settings-and-xml-dedicated-native-reset) [Verification](VALIDATION_LOG.md#calculation-pad-dedicated-native-reset) [Verification](VALIDATION_LOG.md#file-preview-live-native-reset) [Verification](VALIDATION_LOG.md#gesture-bind-action-and-settings-window-picker-live-reset) [Verification](VALIDATION_LOG.md#note-editor-child-forms-live-native-reset)
