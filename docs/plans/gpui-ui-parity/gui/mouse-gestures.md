# Mouse Gestures

G21 owns `mouse-gestures`. `mg edit` opens the retained editor. Search and list results open their editor route, and the dashboard handoff carries the stable gesture identity. The editor owns recording and authoring state. The independent app service owns global right-button capture and action dispatch.

| Criterion | Source-backed behavior |
| --- | --- |
| GESTURE-EDITOR-01 | Preserve grouped results, stable selection, labels, enabled state, direction mode and manual tokens. The primary-button editor canvas updates only the bounded recording draft, retains custom labels and stops capture on focus or owner loss. |
| GESTURE-EDITOR-02 | Preserve exact gesture delete confirmation and activation release. Add Gesture immediately persists an empty default entry and offers rename. Cancel rename keeps that entry. Save publishes the accepted transactional database and refreshes runtime, launcher, directory and dashboard. Save failure restores the last committed state. Corrupt storage retains read-only safeguards. |
| GESTURE-EDITOR-03 | Keep authoring distinct from runtime dispatch, practice mode and global right-click policy. Cancel and passive editor opening produce no dispatch. |

Select `gesture_delete_is_queued_until_confirmed`, `cancelling_gesture_delete_keeps_db_and_selection`, `save_failure_restores_committed_dialog_snapshot_and_retains_disk`, `jump_mode_mouse_gestures_review_canvas_capture_retires_when_root_hides` and `practice_mode_suppresses_execute_action`. `G21-EGUI-GESTURE-AUTHORING` verifies the editor route, immediate default add, rename cancellation and return from the binding child. Capture, dispatch and GPUI remain pending.

## Retained GPUI catalog

Stock `mg edit` opens the retained catalog. Checked Add, Rename, Four-direction tokens, Set Query and ordinary local application Execute, individual gesture enablement, global Enabled and Practice use the canonical gesture and Settings owners. [Gesture Execute checkpoint](../CHECKPOINTS.md#p018-checked-local-application-gesture-execute) [Individual gesture enablement](../CHECKPOINTS.md#p018-checked-individual-mouse-gesture-enablement) The retained manager now uses an independent attached workspace frame. The manager also supports checked native Pop Out and Dock. Physical gesture dispatch, click pass-through and the remaining child presentations still require coverage. [Manager attachment checkpoint](../CHECKPOINTS.md#p018-attached-mouse-gestures-manager) [Mouse Gestures checkpoint](../CHECKPOINTS.md#p018-checked-ordinary-mouse-gestures)

[Matched stock egui and GPUI captures](../evidence/visual/mouse-gestures/README.md) document the attached manager before and after the compact toolbar and split catalog reconciliation. Native Pop Out and Dock have been replayed with the same retained editor and an unsaved Directions draft. Recorder parity, Undo and Redo delivery after Dock, and the remaining stock child workflows are open. See the [Mouse Gestures continuation checkpoints](../CHECKPOINTS.md#p018-multiple-execute-bindings).

Checked direction-mode authoring supports 4-way and 8-way selection, manual tokens and captured strokes. A mode-only edit preserves existing tokens, samples, enabled state and bindings. Attached and native Windows replay verified the selected mode, exact numeric hint, recording and Dock. [Matched eight-way evidence](../evidence/visual/mouse-gestures/README.md#gpui-eight-way-direction-authoring)

The selected row Enabled control now works in both direction modes. Windows matched stock exact eight-way enablement, then verified native Disable and Dock preserved the same row and database. [Eight-way enablement replay](../evidence/visual/mouse-gestures/README.md#gpui-eight-way-enabled-replay)


## Binding ordering

Up and Down move complete adjacent entries through checked persistence. Selection follows the moved slot. Mount, snapshot, dirty and busy guards protect the controls. Native interaction and failed persistence remain unverified.

Token Import and Export check host and selection ownership, with draft preservation on failure. [Verification](../VALIDATION_LOG.md#table-utility-docking-and-gesture-token-exchange)

## Dashboard Add destination checkpoint

The retained Gesture Editor accepts Dashboard Add in its attached host, existing native popup or cold remembered-popup host after exact native acknowledgement. Source and destination receipts guard clean drafts and the one-shot name confirmation, and cancellation retires its authority. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diagram-layers-and-gesture-health-add)

## Omni Launch

Rank-zero App, Folder and Bookmark delivery uses guarded launch and terminal settlement. Note, Todo, Calendar and other effects remain pending. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#paste-sequences-membership-and-gesture-omni-launch)

## Omni Note and Calendar

Rank-zero Note and Calendar delivery uses typed receipts, current terminal settlement and rehost guards. Unsupported effects do not fall back to generic execution. Todo Done remains pending. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#mkmacro-membership-and-gesture-omni-note-and-calendar)

## Omni Todo Done

The original rank-zero Todo result uses checked self-publication and terminal settlement. Successful history is recorded. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#missing-membership-and-gesture-omni-todo-done)

## Direct provider associations

Query ExecuteFirst uses checked rank-zero Folder, Bookmark and Web source and settings receipts. One-shot Shell admission and current terminal presentation guard delivery. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-minimaps-and-direct-gesture-associations)

## Gesture Clipboard Modify

Complete ad hoc, named template and saved pipeline results use checked one-shot stamped writes. Superseded Gesture receipts cannot change terminal presentation. Focused verification passed with fake clipboard effects. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diagram-authoring-templates-and-gesture-clipboard-modify)

## Gesture Clipboard Undo

Query ExecuteFirst can restore the exact Undo record selected at admission. A newer record or superseded Gesture prevents the write. Success keeps Search state and follows stock Undo presentation without history. Focused verification used fake clipboard effects. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-marquee-and-gesture-clipboard-undo)

## Gesture Snippet Run

Exact rank-zero named Snippet Run supports plain text and automatic date, time and clipboard values. A current source and one-shot stamped write guard delivery. Delayed dismissal accepts the owned query clear and rejects superseding changes. Prompted and window-title snippets remain pending. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#inline-visual-labels-and-gesture-snippet-run)

## Prompted Gesture Snippet Run

Named Gesture results can open the shared field prompt or use protected window-title context. Source review cleared the title fallback and stale prompt feedback corrections. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-object-picker-and-prompted-gesture-snippet-run)

## Gesture Window Search Switch

Direct Window Search Switch is in progress. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-frame-membership-and-gesture-window-search-switch)

## Gesture Timestamp Copy

Gesture Timestamp Copy uses the shared stamped acquired writer with checked authority and fake clipboard verification. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#standalone-frames-and-gesture-timestamp-copy)

## Gesture IP Copy

Gesture IP Copy uses checked stamped clipboard authority. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#lane-orientation-and-gesture-ip-copy)

## Gesture Clipboard Modify Open

Gesture Clipboard Modify Open uses guarded prompt and cold provisional rollback handling. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#connector-endpoints-and-gesture-clipboard-modify-open)

## Gesture Snippets Open

Gesture Open supports the bare Snippets editor. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#two-click-connectors-and-gesture-snippets-open)

## Gesture Note Open

Rank-zero Gesture Note Open pins the parent before projection and preserves active aliases. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-export-and-gesture-note-open)

## Gesture Timer Start/Alarm Set

Gesture Timer Start and Alarm Set use checked queued prompt dismissal. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-source-export-and-gesture-timer-startalarm-set)

## Gesture Calendar Open

Bare Gesture Calendar Open guards the prompt and shared lock. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#rendered-mermaid-export-and-gesture-calendar-open)

## Gesture Todo edit Open

Gesture Todo edit Open uses the checked editor route. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#drawio-export-review-and-gesture-todo-edit-open)

## Gesture File Search Start

Exact scoped Gesture File Search Start uses checked admission. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#drawio-reviewed-import-and-gesture-file-search-start)

## Gesture Calculator Copy

Gesture Calculator scalar Copy guards the stamped writer and preserves stock history ordering. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-import-and-convert-visual-copy-and-gesture-calculator-copy)

## Gesture Unit Convert Copy

Gesture Unit Convert Copy uses checked stamped writes with a strict prompt guard. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-suggestions-and-gesture-unit-convert-copy)

## Gesture Base Convert Copy

Gesture Base Convert Copy uses checked clipboard authority. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-global-colors-and-gesture-base-convert-copy)

## Gesture Text Case Copy

Gesture Text Case Copy uses literal GPUI matching and checked clipboard authority. Stock reserved-looking behavior needs native comparison. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-move-snapping-and-gesture-text-case-copy)

## Gesture Snippet Edit Open

Named Gesture Snippet Edit Open guards the exact popup commit. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#retained-structural-mermaid-preview-and-gesture-snippet-edit-open)

## Gesture Date Arithmetic Copy

Gesture Date Arithmetic Copy uses the frozen relative result. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#flowchart-node-authoring-and-gesture-date-arithmetic-copy)

## Gesture Virtual Desktop Switch

Gesture Virtual Desktop Switch settles the exact stock query without presentation when no target is foreground. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#flowchart-edge-authoring-and-gesture-virtual-desktop-switch)

## Gesture Stopwatch commands

Grouped Gesture Stopwatch commands exclude Gesture from stale fallback. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-group-authoring-and-gesture-stopwatch-commands)

## Gesture Browser Tab Switch

Gesture Browser Tab Switch checks the warm target and first cold ticket. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-auto-layout-and-gesture-browser-tab-switch)

## Gesture Timer Pause/Resume

Gesture Timer Pause/Resume checks the exact timer occurrence. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-direction-and-gesture-timer-pauseresume)

## Gesture Media control

Gesture Media control checks the actual clip and 1x playback. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#structural-editor-world-space-camera-and-gesture-media-control)

## Gesture Tempfile Create/Open

Gesture Tempfile Create/Open checks raw and filtered effective queries and preserves created bytes. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#structural-canvas-selection-and-gesture-tempfile-createopen)

## Gesture Clipboard History Open

Bare Gesture Clipboard History Open uses guarded native entry. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#structural-node-drag-and-gesture-clipboard-history-open)

## Gesture Task Manager Open

Gesture Task Manager Open checks capture authority. Native, visual and formal acceptance remain pending. Nextest reports 389/389 passed. [Verification](../VALIDATION_LOG.md#mermaid-remove-selectionselect-all-and-gesture-task-manager-open)

## Gesture JSON Utility Open

Grouped Gesture JSON Utility Open uses checked editor admission. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-keyboard-nudge-and-gesture-json-utility-open)

## Gesture Diff Open

Gesture Diff Open uses checked editor admission. Native, visual and formal acceptance remain pending, including child IME/capture and deferred auto compare. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-templates-and-gesture-diff-open)

## Gesture Regex Tester Open

Gesture Regex Tester Open uses checked editor admission. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#legacy-mermaid-preview-recovery-and-gesture-regex-tester-open)

## Gesture XML Toolkit Open

Gesture XML Toolkit Open uses checked admission without file, schema or clipboard effects. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#diagram-recents-and-gesture-xml-toolkit-open)

## Gesture Markdown Studio Open

Gesture Markdown Studio Open retains the draft and selection. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#duplicate-recent-diagram-and-gesture-markdown-studio-open)

## Gesture Date Studio Open

Exact Gesture Date Studio Open uses checked admission. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#diagram-source-tabshifttab-and-gesture-date-studio-open)

## Markdown cold Gesture Pop Out

Cold Markdown Gesture Pop Out lease repair covers the matrix and rollback model. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-show-preview-and-markdown-cold-gesture-pop-out)

## Deferred Gesture Pop Out

JSON, Diff and Regex cold Gesture Pop Out lease repair passed focused verification. Writer-acquisition revocation/popup and native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#mermaid-help-copyopen-and-deferred-gesture-pop-out)

## Clipboard deferred Pop Out

Clipboard History and Modify cold Pop Out bind cancellation to the exact live editor and avoid premature clipboard reads. Native scroll, focus and staged editor checks, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#bounded-mermaid-help-guide-and-clipboard-deferred-pop-out)

## Gesture Diagram Studio Open

Exact Diagram Studio Gesture Open preserves the distinct Viewer origin. Native pointer rebind, popup, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-sourcepreview-splitter-and-gesture-diagram-studio-open)

## Gesture Mouse Settings Open

Exact two-alias Mouse Settings Open retains the mouse draft and section. Native nested divider/scroll, both Gesture aliases and cold popup, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#structural-mermaid-inspectorcanvas-split-and-gesture-mouse-settings-open)

## Gesture Pinboard List

Exact Gesture Pinboard List uses checked admission. This route performs no capture or clipboard effects. Native exact row click/focus and Pinboard settlement, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#diagram-structure-lists-and-gesture-pinboard-list)

## Gesture Password Open

Exact Gesture Password Open avoids generation and copying. Native sidebar focus/drag, warm/cold Gesture and visual/formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-properties-sidebar-and-gesture-password-open)

## Gesture Convert Panel Open

Convert Panel Gesture Open uses stock raw-prefix rank-zero behavior. No explicit conversion or clipboard action is performed. Native nested scrolling/camera and dock focus, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-canvas-height-and-gesture-convert-panel-open)

## Calculation Pad Gesture Open

Exact Calculation Pad Gesture Open uses retained editor and recovery authority. Focused verification covers warm focus and rollback when settlement fails. No evaluation or clipboard action is requested. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#calculation-pad-exact-gesture-open)

## Quick Notes Gesture Open

Exact bare note and notes Gesture Open retains filter and draft through checked cold and warm admission. No write or clipboard effect is requested. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#quick-notes-exact-gesture-open)

## Paste Sequences Gesture Open

The four aliases paste, paste open, paste :open and paste:open use exact rank-zero admission to the retained editor in warm and cold states. No playback or clipboard action is requested. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#passive-paste-sequences-gesture-open)

## Quick Notes Gesture reload

Explicit note reload and notes reload use the existing worker and a single epoch. Audit records successful reloads. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#explicit-quick-notes-reload-gesture)

## Timer/Alarm Guided Gesture Open

Exact bare Timer/Alarm Guided Open uses a strict receipt to open the existing dialog without scheduling. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#exact-timeralarm-guided-gesture-open)

## Gesture Tmp Open

Exact bare Tmp Gesture Open retains the distinct form and draft without a file write. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#bare-tmp-gesture-open)

## Catalog row enablement and edit order

Paired Windows replay verified row enablement, byte-identical rename and delete, and sorted presentation with stable selection across attached and native views. A dirty GPUI direction draft disabled catalog mutations and Reload until restored. Physical gesture recognition, wider bindings, Jump and full visual acceptance remain open. [Evidence](../VALIDATION_LOG.md#g21-p018-gesture-catalog-row-enablement)
