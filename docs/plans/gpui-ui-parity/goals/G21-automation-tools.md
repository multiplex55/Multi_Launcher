# G21 — Paste Sequences, Mouse Gestures, and Hot Folder

**Status: in progress.** The shared Paste Sequences catalog and checked native/attached authoring are available. The original A–D acceptance remains open. Use the initiative's single branch. Keep egui as the no-argument default and GPUI as the opt-in native frontend.

## Objective and dependencies

Recreate all three automation tool families, including editors, source/action pickers, runtime status, settings, confirmations, and hidden-launcher operation. Preserve their existing execution services and explicit action boundaries. Opening a manager or preview must never start automation as a side effect of the UI migration.

Requires G00–G04 and G05 common routes, utility hosts, settings integration, focus, and confirmations. Consume existing clipboard/snippet, macro, hotkey, and command services through their shared boundaries. Track dependencies on G19 for macro target authoring and G24 for Hotkey Directory navigation without duplicating those editors. Follow [REQUIREMENTS](../REQUIREMENTS.md) and [VALIDATION_STRATEGY](../VALIDATION_STRATEGY.md).

G06 owns the Settings shell; G21 owns specialized Paste/Gesture/Hot Folder controls and child pickers end-to-end. Their acceptance remains pending until this goal verifies them.

## Source seeds and ownership

Baseline: `multiplex55/Multi_Launcher` at `f7bc610a86bcad1c14b69dce65b1d804df1b7934`.

- [Paste Sequences UI](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/gui/paste_sequence_dialog.rs), with `src/paste_sequence.rs` and `src/paste_sequence/` owning admission/playback.
- [Gesture editor](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/gui/mouse_gestures_dialog.rs) and [gesture settings](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/gui/mouse_gesture_settings_dialog.rs).
- [Gesture plugin settings](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/plugins/mouse_gestures.rs): contains additional settings UI and a window-ignore picker outside `src/gui`.
- [Hot Folder manager](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/gui/hotfolder_dialog.rs), its dispatch/runtime adapters, and `src/hotfolder/`.

Application-owned services retain hotkeys, mouse hooks, clipboard ownership, file watchers, execution, persistence, and authorization fingerprints. GPUI owns draft editors, presentation, and user intents. Closing or docking a UI must not recreate its worker or change a service's run state.

## Per-GUI parity scope

Paste Sequences includes saved-list search, ordered steps, snippet/clipboard source pickers, literal-text editing, hidden previews, reordering, optional Start hotkey, Save, Run Once, runtime status, Cancel Run, and Playback Settings. Preserve Automatic, Manual advance, and Paste-to-Advance, including their distinct delay rules. Source selection does not paste or evaluate templates; insertion revalidates identity. Preserve content-save/shortcut-partial-success reporting, current-target behavior, draft retention, explicit clipboard actions, and newer-external-clipboard ownership.

Mouse Gestures includes the gesture list/tree, recording/editing, labels, all binding kinds, action/query choices, conflicts/search, delete confirmation, corruption/read-only recovery, statistics where exposed, dedicated settings, plugin settings, and ignore-window selection. Include the native gesture trail/hint presentation wherever the existing UI owns it. Preserve right-click pass-through/cancel/no-match behavior, stable tokens, source revision checks, and settings Save/Cancel semantics. Do not replace settings-only popup content with a placeholder.

Hot Folder includes rule list, new/edit forms, root/destination pickers, filters/conditions, action or exact macro selection, sample-file picker, Test Rule, enable/disable, strong confirmation, Pause/resume, runtime status, terminal history, and receipts. New/imported/changed rules remain disabled pending the existing enable flow. Test Rule remains read-only and cannot admit live work. Closing the manager leaves the app-owned service running; Pause and plugin disable retain their distinct semantics.

## Checkpoints

### G21-A — Establish explicit service/view boundaries

**Status: in progress.** The shared sequence catalog and checked GPUI editor are available. The three-host completion criterion remains open. **Owner:** G21 implementer. Existing automation services own execution.

**Work:** inventory every UI entry and settings callback; map draft, saved, acknowledged-runtime, and transient states; bind GPUI to existing service snapshots and typed intents.

**Invariants:** no duplicate hooks/watchers; rendering causes no execution; stale selections cannot bind replaced sources.

**Evidence:** source-to-parity rows, reference runs, and focused admission/state tests.

**Done:** three GPUI hosts can inspect the existing state without changing it.

#### A1 — Share the passive saved-sequence catalog

Project the existing `SequenceSnapshot` revision and ordered rows of stable `SequenceId`, name and step count in `src/paste_sequence.rs`. Preserve empty and load-error states. Keep `SequenceStore` as persistence owner. The projection excludes step bodies, protected clipboard content, prepared runs and shortcut state. In the existing egui `PasteSequenceDialog::saved_sequence_list`, render the lightweight rows and resolve an accepted ID against the owner snapshot before selecting it. Preserve directory reveal, native widget and Jump Mode identities, drafts and playback state.

The real Open route captures the foreground origin and protected clipboard context before focusing the editor. The retained GPUI host uses the shared capture boundary. Production playback ownership and its acknowledged `SequenceRoutePresentation` remain part of G21-B.

Verify exact order, IDs, counts and exclusion of synthetic body data, then select `paste_saved_row_native_identity_survives_removal_of_an_earlier_row` and `search_actions_contain_only_stable_ids_and_command_opens_editor`. Use only a temporary data store and synthetic context with both Paste Sequence shortcut settings disabled before application construction. A1 ends when the actual egui list uses the projection, selection leaves playback idle and fixture bytes stay unchanged. G21-A still requires the three actual GPUI inspection hosts.

G21-A1 passed the locked build, three focused library cases and a Windows replay of the actual egui saved list. Alpha and Beta each selected their exact draft and playback stayed Idle. Cancel left the fixture bytes unchanged. Continue with checked GPUI Open and retained authoring. [Evidence](../evidence/visual/paste-sequences/README.md#shared-saved-catalog-replay).

### G21-B — Complete Paste Sequences

**Status: in progress.** Checked authoring, source picker selection, mixed Preview and Automatic and Manual Ready controls have matched Windows evidence across both hosts. The explicit runtime uses the shared controller. Continue with Playback Settings. Real playback effects, named routes, Paste-to-Advance and live shortcuts retain their native and functional acceptance criteria. [Mixed Preview evidence](../evidence/visual/paste-sequences/README.md#gpui-source-pickers-and-mixed-preview-replay) · [Playback evidence](../evidence/visual/paste-sequences/README.md#gpui-explicit-playback-controls-replay)

**Owner:** GPUI sequence editor/pickers; shared playback remains authoritative.

**Work:** implement every source, mode, preview, shortcut, status, settings, and cancellation path. Connect normal and Hotkey Directory entry points without overwriting an open draft.

**Invariants:** hidden bodies stay masked; Run Once stays memory-only; newer clipboard contents are not restored over; configured and acknowledged shortcuts remain distinct.

**Evidence:** production-view tests, bounded playback with a disposable target, and clipboard ownership observations.

**Done:** every sequence/editor/settings row works and all three playback modes retain existing semantics.

### G21-C — Complete gestures and Hot Folder

**Status: not started.** **Owner:** GPUI gesture/Hot Folder adapters.

**Work:** implement recording/bindings, settings/ignore picker, Hot Folder authoring/test/confirmation/history, and live status. Reuse common pickers with source-specific validation.

**Invariants:** cancel preserves committed settings; edited rules revoke prior enable authorization; Test Rule has no live effects; source failures retain last-good state as currently specified.

**Evidence:** focused UI/service tests, temporary-folder rule fixtures, and native right-click/cancel behavior.

**Done:** both tools and all nested/settings-only surfaces match the baseline.

### G21-D — Verify hidden operation and cross-tool ownership

**Status: not started.** **Owner:** G21 implementer; review hotkey, clipboard, and service lifecycle changes.

**Work:** test hide/reopen, pop-out/dock, restart persistence, conflicting shortcuts, lost targets, and affected egui paths. Reconcile every settings callback against the inventory.

**Invariants:** UI closure does not duplicate or accidentally stop background services; no GPUI route opens egui; rejected actions do not silently mutate bindings.

**Evidence:** scoped results, native observations, parity closure, and checkpoint commits.

**Done:** all mandatory service, UI, and native evidence is recorded.

## Focused validation and continuation

Existing targets include `mouse_gestures_db`, `mouse_gestures_service`, and `mouse_gestures_ui`. Exact tests include `paste_settings_toolbar_opens_main_section_without_losing_an_open_draft`, `paste_sequence_editor_third_mode_preserves_delay_and_run_once_stays_prompted_memory_only`, `hosted_picker_checks_session_epoch_and_current_ignore_basis`, `gesture_delete_is_queued_until_confirmed`, `hotfolder_editor_popup_and_path_ticket_are_bound`, and `m10e_test_rule_reads_sample_metadata_without_live_runtime_effects`. Discover current compiled targets and select affected tests; add GPUI cases for changed behavior boundaries.

Finish only when all editors, runtime displays, nested pickers, and settings are verified. Commit coherent checkpoints, update the ledger, and continue the next ready goal. Keep blocked native evidence explicit. Do not run full nextest for each automation form or revive historical broad acceptance procedures.


## Gesture binding ordering

The editor supports checked adjacent moves of complete binding entries. Selection follows the moved slot, and mount, current snapshot, dirty and busy guards protect the controls. Native interaction and failed persistence remain unverified. [Verification](../VALIDATION_LOG.md#designer-test-and-gesture-ordering)

## Gesture Health Add native destinations

The Gesture Editor receives checked Dashboard Add in the attached host, existing native popup or cold remembered-popup destination. Exact activation epoch, source and destination authority, queued visibility guards, clean drafts and one-shot name submission protect admission. Source review and focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diagram-layers-and-gesture-health-add)

## Paste Sequences membership and Gesture Omni Launch

Paste Sequences membership uses the existing checked route owner and settings rollback. Stock omitted controls are preserved. Gesture Omni Launch guards rank-zero App, Folder and Bookmark delivery through terminal settlement. Note, Todo, Calendar and other effects remain pending. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#paste-sequences-membership-and-gesture-omni-launch)

## MkMacro membership and Gesture Omni Note and Calendar

MkMacro membership uses checked macro-only route settlement and preserves the exact runtime owner. Ordinary macro routes wait during pending membership changes. Gesture Omni Note and Calendar use typed delivery with current terminal and rehost guards. Todo Done remains pending. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#mkmacro-membership-and-gesture-omni-note-and-calendar)


## Direct Gesture associations

Query ExecuteFirst binds exact rank-zero Folder, Bookmark and Web results to checked source, settings and one-shot Shell authority. Superseded receipts cannot settle the presentation. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-minimaps-and-direct-gesture-associations)

## Gesture Clipboard Modify

P0.18/P0.07 admits complete ad hoc, named template and saved pipeline results through the shared stamped writer. The original Gesture receipt guards one-shot write admission and terminal presentation. Rejected writes preserve prior Undo. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diagram-authoring-templates-and-gesture-clipboard-modify)

## Gesture Clipboard Undo

Rank-zero Undo binds the exact shared record revision and rechecks one-shot authority at the stamped writer. Superseded work preserves Undo and cannot change presentation. Stock Undo keeps Search and skips history. Focused fake-clipboard verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-marquee-and-gesture-clipboard-undo)

## Gesture Snippet Run

Rank-zero named Snippet Run admits plain text and automatic date, time and clipboard values. The shared invocation rereads the exact entry and claims the stamped writer once. Delayed dismissal checks the owned query clear and rejects superseding changes. Prompted and window-title snippets remain pending. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#inline-visual-labels-and-gesture-snippet-run)

## Prompted Gesture Snippet Run

The planned extension reuses the snippet field prompt and protected system context for exact named Gesture results. Title fallback and stale prompt feedback corrections remain under review. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-object-picker-and-prompted-gesture-snippet-run)

## Gesture Window Search Switch

Direct Gesture Window Search Switch binds rank-zero results and checks native target identity, visibility and asynchronous cleanup. Source review, focused verification and native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-frame-membership-and-gesture-window-search-switch)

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

P0.18 Gesture Calculator scalar Copy guards the stamped writer and preserves stock history ordering. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-import-and-convert-visual-copy-and-gesture-calculator-copy)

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

Cold Gesture Pop Out lease repair covers the matrix and rollback model. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-show-preview-and-markdown-cold-gesture-pop-out)

## Deferred Gesture Pop Out

JSON, Diff and Regex cold Gesture Pop Out lease repair passed focused verification. Writer-acquisition revocation/popup and native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#mermaid-help-copyopen-and-deferred-gesture-pop-out)

## Clipboard deferred Pop Out

Clipboard History and Modify cold Pop Out use exact live editor cancellation and avoid premature clipboard reads. Native scroll, focus and staged editor checks, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#bounded-mermaid-help-guide-and-clipboard-deferred-pop-out)

## Gesture Diagram Studio Open

Exact Diagram Studio Gesture Open preserves the distinct Viewer origin. Native pointer rebind, popup, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#mermaid-sourcepreview-splitter-and-gesture-diagram-studio-open)

## Gesture Mouse Settings Open

Exact two-alias Mouse Settings Open retains the mouse draft and section. Native nested divider/scroll, both Gesture aliases and cold popup, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#structural-mermaid-inspectorcanvas-split-and-gesture-mouse-settings-open)

## Gesture Pinboard List

Exact Gesture Pinboard List uses checked admission. Native exact row click/focus and Pinboard settlement, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#diagram-structure-lists-and-gesture-pinboard-list)

## Gesture Password Open

Exact Gesture Password Open avoids generation and copying. Native sidebar focus/drag, warm/cold Gesture and visual/formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-properties-sidebar-and-gesture-password-open)

## Gesture Convert Panel Open

Convert Panel Gesture Open uses stock raw-prefix rank-zero behavior. No explicit conversion or clipboard action is performed. Native nested scrolling/camera and dock focus, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-canvas-height-and-gesture-convert-panel-open)

## Passive Paste Sequences Gesture Open

Exact rank-zero Gesture Open supports paste, paste open, paste :open and paste:open. Retained warm and cold admission avoids playback and clipboard actions. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#passive-paste-sequences-gesture-open)

## Timer/Alarm Guided Gesture Open

Exact bare Timer/Alarm Guided Open uses a strict receipt without scheduling. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#exact-timeralarm-guided-gesture-open)
