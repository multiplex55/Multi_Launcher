# G20 — Radial runtime and Radial Designer

Timer Show now selects the exact live occurrence through guarded workspace admission. Existing drafts are preserved, rejected popup admission rolls back, and reopened workspaces restart their single-flight tick. Focused verification passed 287/287. Native selection, focus and timing remain pending. [Verification](../VALIDATION_LOG.md#todo-membership-and-timer-show)


## Designer Missing query

Designer binds the first stock-ranked unique custom Ready or Uncertain row to checked repair admission. Canonical source and receipt checks precede delivery, and rejected admission preserves visibility rollback. A completed clean scan alone permits empty fallback. [Verification](../VALIDATION_LOG.md#designer-missing-and-dashboard-volume)


## Designer Todo checked commands

ExecuteFirst supports Todo edit and exact Todo links through the shared read-only projection and checked navigation. Owner replacement, duplicate rows and unresolved links are rejected. Rejected navigation restores prior visibility. Existing Todo dialog and query fallback remain available. Mutating commands, fuzzy links and other providers remain open. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#designer-todo-and-dashboard-system-status)

## Designer Calculator ExecuteFirst

Read-only asynchronous Calculator projection preserves stock ranking. Checked dispatch shares copy and history handling with the provider, recording once in either save mode. Valid empty results allow fallback. Other asynchronous, contextual and destructive providers remain open. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#designer-calculator-and-dashboard-browser-tabs)

**Status: in implementation.** Runtime R1 has scoped automated evidence. R2, Designer, native evidence and formal acceptance remain pending. Use the initiative's single branch. egui remains the default and GPUI is explicitly selected.

R1 binds the persisted radial document and routes to one active invocation. Hook admission preserves passive playback and legacy polling uses the authoritative shared route. Controller wake, session, notice, feedback, Show/Close and failure fallback are connected. Preparation is refused and retired until the R2 GPUI preparation, deferred and dispatch bridge is available. Startup uses one validated document and sequence snapshot with disabled and invalid safeguards. [Receipts](../VALIDATION_LOG.md#radial-runtime-r1-and-mkmacro-visual-conditions)

## Objective and dependencies

Provide both halves of the radial feature from GPUI startup: the invoked radial interface and the complete stable-ID Radial Designer with all children. Preserve activation, hit testing, submenu navigation, action execution, editing, previews, assets, shortcuts, import/export, and persistence. Reuse an existing independent non-egui native runtime substrate where appropriate; recreate all egui control surfaces in GPUI. A visually polished static wheel is not an acceptable replacement for the current interaction model.

Requires G00–G04 and G05 common routes/hosts/focus. G01 must already establish the feasible Windows presentation, input, and lifecycle approach; this goal completes the real feature instead of discovering fundamental overlay feasibility late. Coordinate capture handoffs with G19/G22 and action-selection services with their existing owners. Apply [REQUIREMENTS](../REQUIREMENTS.md) and [VALIDATION_STRATEGY](../VALIDATION_STRATEGY.md).

G06 owns the Settings shell; G20 owns specialized radial controls and their end-to-end evidence.

## Source seeds and architectural boundary

Baseline: `multiplex55/Multi_Launcher`, `f7bc610a86bcad1c14b69dce65b1d804df1b7934`.

- [Designer root](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/gui/radial_editor/mod.rs), with `action_editor`, `appearance`, `asset_picker`, `audio_controls`, `canvas`, `import_export`, `preview`, `skin_editor`, and `work_area` children.
- [Runtime rendering](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/radial/render.rs), [controller](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/radial/controller.rs), and [native integration](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/radial/native.rs).
- [Authoring service](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/radial/authoring.rs), `src/radial/authoring/menu.rs`, and `src/gui/radial_actions.rs`.

Keep radial documents, stable selection, invocation context, authoring transactions, action dispatch, geometry, and package validation in their shared owners. The active frontend owns its presentation and input adapter. Existing independent native rendering/services may remain; GPUI must never route into an egui designer or initialize an eframe overlay as a shortcut. This goal does not require rewriting a working non-egui native compositor merely to rename its owner.

## Per-GUI parity scope

Inventory each runtime layout/interaction mode, ring/cell state, submenu presentation, dynamic-source presentation, tooltip, disabled state, control, invocation path, and after-action policy found in the current model. Preserve frontmost ownership, protective gaps, true exterior dismissal, ancestor behavior, transparent-cell hit regions, text/media/audio presentation, and action handoffs. Preserve capture cleanup ordering when radial launches another native tool.

Designer scope includes menu/tree search, selection/reveal, rings/cells/submenus, canvas editing/placement, navigation history, action/query bindings, bulk edits, properties, appearance/skin/font/assets/audio, shortcuts/triggers, work-area geometry, embedded/live/native preview, import/export, Apply/Save/revert, and conflicts. Track all named children, including Cell properties, Unsaved cell properties, Add to radial, Unsaved radial changes, Delete impact, Delete populated ring, and Resolve populated cells.

Preserve draft guards when navigating or closing, the distinction between Apply and Save, explicit conflict resolution, stable IDs across reorder/rename, and pending-request identities. Source-specific dynamic settings and radial settings belong in the inventory even when their data is outside `src/gui`. Match topmost/placement policy and independent child focus; no missing editor may be replaced by raw JSON editing.

## Checkpoints

### G20-A — Bind the runtime to the selected frontend

**Status: not started.** **Owner:** G20 implementer; shared radial controller owns behavior.

**Work:** reconcile G01's proof with actual invocation/controller/native paths; map complete runtime and designer surfaces; establish GPUI scene/input adapters and command handoff.

**Invariants:** one invocation/session owner; no duplicated action dispatch; geometry and identity remain shared; inactive frontend creates no windows.

**Evidence:** source maps, reference scenes, existing geometry tests, and a real GPUI runtime invocation.

**Done:** the current radial document opens through GPUI with correct cancellation and native cleanup.

### G20-B — Complete runtime behavior

**Status: not started.** **Owner:** GPUI radial presentation/input adapter.

**Work:** implement all discovered layouts, modes, submenus, dynamic entries, hit regions, tooltips, control states, audio/media, shortcuts, and after-action transitions.

**Invariants:** frontmost visual/interactive ownership agrees; protective gaps never launch an unintended action; stale sessions cannot dispatch.

**Evidence:** scene/hit-test fixtures and native pointer/keyboard sequences, including cancel and a capture-tool handoff.

**Done:** every runtime parity row meets its interaction and native acceptance cases.

### G20-C — Complete Designer and all children

**Status: not started.** **Owner:** GPUI Designer adapters; shared authoring service remains authoritative.

**Work:** implement tree/canvas/properties, catalogs, appearance, packages, previews, shortcuts, and every confirmation/picker. Preserve draft state through resize, host changes, and async preview completion.

**Invariants:** unsaved navigation guards survive; bulk edit binds to the exact selection/generation; imports and deletes remain explicit; preview cancellation restores authoritative state.

**Evidence:** production-view workflows, saved-package comparisons, child-focus captures, and reference visual review.

**Done:** a user can author, preview, save, reload, and invoke equivalent menus entirely in GPUI.

### G20-D — Reconcile parity and native stability

**Status: not started.** **Owner:** G20 implementer; bounded review of sessions and action handoffs.

**Work:** resolve coverage gaps; check monitor placement, repeated opening, foreground changes, hidden launcher operation, external file conflicts, and egui fallback.

**Invariants:** no orphan windows/hooks; no unbounded idle refresh; existing documents and settings remain compatible.

**Evidence:** scoped test results, representative native observations, completed parity ledger, and checkpoint commits.

**Done:** runtime and all Designer surfaces satisfy mandatory behavior and Windows evidence.

## Focused validation and continuation

Actual tests include `layered_scene_preserves_frame_identity_and_frontmost_hit_priority`, `internal_gap_is_protective_and_true_exterior_is_not_owned`, `transparent_pixels_inside_a_circle_still_belong_to_the_cell`, `bulk_edit_buffers_are_bound_to_exact_selection_and_generation`, `tree_search_navigation_guard_supports_cancel_discard_and_apply`, and `designer_viewport_matches_launcher_topmost_policy`. Discover their current targets and run affected filters. Retain their behavioral purpose when changing rendering internals.

`radial_acceptance` and `perf_radial_probe` exist as feature-gated binaries. Reuse only bounded checks that address this migration's actual changes; historical acceptance suites do not become mandatory in full. Record native evidence separately from headless results. Complete the ledger and continue the next ready goal; unresolved native or child-surface behavior remains an explicit blocker rather than an accepted omission.

## R2 runtime bridge

GPUI preparation and dispatch use shared binding resolution, frozen action handoffs, KeepOpen token ownership and restart fencing. Dynamic application and eligible launcher rows are supported. Other dynamic sources, automatic ExecuteFirst, Designer and native acceptance remain pending. Static review cleared after corrections. Focused Nextest passed 149/149. Native, visual and formal acceptance remain pending. [Receipt](../VALIDATION_LOG.md#radial-r2-bridge-and-nested-condition-pickers)

## Retained dynamic source projection

Retained sources now project favorites, recent, clipboard, snippets, notes, macros, windows and dashboard rows. Clipboard and window snapshots pair rows with their revisions. Static re-review cleared the identity correction. Window, clipboard, macro, note and snippet execution remains unavailable pending checked owner handoffs. Automatic ExecuteFirst and Designer remain pending. Focused Nextest passed 60/60. Native acceptance remains pending. [Receipt](../VALIDATION_LOG.md#nested-image-assets-and-radial-source-projection)

## Checked dispatch and Designer foundation

Checked window, clipboard and plain/automatic snippet copy routes retain source identity and record shared command outcomes once. Static review cleared hidden-launcher dispatch, catalog receipt and history handling findings. The retained Designer supports stable-ID menu, ring and cell editing and shared persistence with guarded navigation and close. Property buffers bind to selection and generation. Focused verification is pending. Prompted snippets, macro and note dispatch, ExecuteFirst, full skin/resource and action selection, native preview and acceptance remain pending.
Focused Nextest passed 205/205 after Designer compilation corrections. Native acceptance remains pending. [Receipt](../VALIDATION_LOG.md#radial-designer-and-checked-dispatch)

## Skin authoring and automatic query resolution

G20 shares skin editing operations with the legacy editor. GPUI supports skin creation, duplication, guarded deletion, assignment, inherited style editing and managed asset import. Picker ownership guards closure and commit. Static review cleared parent-style resolution and picker lifetime findings.

ExecuteFirst resolves terminal local and stateless web searches while preserving ordinary launcher state. It freezes the first result and revalidates its identity. Default queries can fall back to manual search until retained and asynchronous provider adapters are implemented. Package workflows, audio, preview, prompted snippets, macro and note dispatch remain open. Focused verification is recorded in the validation log. Native, visual and formal acceptance remain pending.

Focused Nextest passed 277/277 after compilation corrections. [Receipt](../VALIDATION_LOG.md#radial-skin-authoring-and-terminal-query-resolution) records the command and results. Native acceptance and full provider coverage remain pending.

## Package workflows and retained query projection

Designer package controls support checked .mlradial and Radify/RM4 previews, reviewed create-new or backup-confirmed replacement, persisted menu and skin export, and explicit sound audition and stop. Session, selection, generation and baseline receipts fence asynchronous delivery. Preview alone leaves the draft unchanged.

ExecuteFirst uses retained provider projections, isolated history and foreground publication gates before ranking. Stateful owners without a usable receipt still require manual search. Active stateful terminal adapters, prompted snippet, macro and note dispatch, embedded/native preview, native and visual verification, and formal acceptance remain pending. Focused verification is recorded in the validation log.

Verification recorded 210/214 on the initial broad run and 4/4 on the focused rerun after reviewed fixture corrections. The broad filter was not rerun. See the [receipts](../VALIDATION_LOG.md#radial-package-and-retained-query-verification). Native, visual and formal acceptance remain pending.

The committed broad rerun passed 214/214 on clean `914fb37381318d446cd13109e03372310b5c80e4`. See the [verification receipts](../VALIDATION_LOG.md#radial-package-and-retained-query-verification). Native, visual and formal acceptance remain pending.

## Draft preview and saved actions

The Designer embeds a static draft preview and owns a native preview lease. Production invocation is suppressed during native preview. An early native update failure retires the exact live lease with a strictly newer sequence before frontend exclusivity is cleared. Static re-review cleared the correction covered by `stale_baseline_update_retires_only_the_exact_live_lease`.

Dynamic macro and note reveal checks source identity. Macro enablement is checked during projection, identity validation, dispatch and before and after preparation. Saved macro execution carries the external keyboard target captured at radial preparation through Reveal or direct execution. `KeyboardRun::capture_radial` rejects a missing target and does not consult an unrelated global reveal origin. Static re-review cleared the correction.

Combined focused Nextest passed 357/357 after a test-only boxed Note Editor fixture correction and an elevated PDF filesystem check. Interactive embedded cascades, animation and live refresh, prompted snippets, remaining active asynchronous query owners, native focus and visual evidence, and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#radial-draft-preview-and-saved-actions)

### Interactive preview and prompted snippets

Embedded preview uses shared navigation and composition for cascades, animation and live draft refresh. Paint receipts reject stale handlers and stable geometry preserves clicks across animation frames. Invalid and outside releases retire presses. Native preview and restart admission fence embedded input.

Prompted and system-only snippets retain checked alias, command and snapshot identity through reveal and submission. The original external context and ordinary launcher state are preserved. Invocation receipts fence queued dispatch and copying through supersession, restart and native preview takeover. Independent review cleared corrections. The corrected combined rerun passed 483/483. Active asynchronous providers and native, visual and formal acceptance remain open. [Verification](../VALIDATION_LOG.md#interactive-radial-preview-and-prompted-snippets)


## Windows queries and action selection

Asynchronous Windows results retain invocation, configuration, catalog, membership and native target identity. Checked close honors destructive confirmation settings and uses a single-use target-labelled review. The Designer supports catalog and contextual actions and typed query and command bindings in atomic primary, alternate, center and background edits. Selection and lifecycle guards protect edits. Independent review cleared corrections. Focused verification passed 247/247 with expanded filesystem access. Native acceptance remains pending. File Search, Calculator, relationship, Todo and other query owners and bulk/tree workflows remain open.

## File Search and scoped bulk editing

File Search projects terminal results independently using the stock typed classifier, canonical root, provider ordering and filters. Checked popup and reveal handoffs require actual admission and retain modal, focus, native scope, rehost, picker, restart and epoch guards through asynchronous validation. Settings acknowledgement invalidates the receipt.

Designer tree and search use stable IDs. Modifier selection tracks primary and member identity across canvas and tree. Scoped bulk label, style and policy edits validate atomically, including managed media, mixed values, reset and blockers. Independent review cleared the changes. Focused verification passed 718/718 with expanded access. Calculator and other query owners, native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#radial-file-search-and-bulk-verification)

## Calculator and cell input authoring

Calculator projects read-only scalar results and exact stock history. Scalar activation defers one stock append before checked copy for both save-on-enter modes. Saved history copies only after exact index and entry revalidation. Settings epoch, invocation, catalog and restart guard authority.

Designer cell shortcuts and hotstrings support add, edit and remove using stable IDs. Whole-candidate validation checks scope, gesture and case and reports path-specific errors. Modal ownership, selection, generation and focused Escape are guarded. Atomic edits support undo and explicit Save without live registration.

Independent reviews cleared corrections. Focused verification passed 212/212. Native clipboard, modal and focus behavior, visual and formal acceptance remain pending. Relationship, Todo, remaining providers and appearance gallery/source gates remain open. [Verification](../VALIDATION_LOG.md#radial-calculator-and-cell-input-authoring)

## Relationships, Todo mentions and appearance gallery

Note relationship projection uses shared scoring and ranking on an independent worker without foreground installation. The exact selected note and source guard native open, with one query history. Todo mentions use the durable projection and checked RadialSaved reveal, retaining native, root, modal, focus, restart and configuration guards. Todo direct/edit and Todo Links remain pending.

The appearance gallery retains the explicit destination and exact authored ID. A shared proposal preserves Simple value provenance and reset masks. Candidate navigation and preview do not modify the draft before atomic Apply. Cancel retires the candidate. Paged thumbnails have bounded correlation, cache and interest ownership. Blocked retirement and resource refresh guard stale Apply. Native controls are disabled during candidate preview.

Independent reviews cleared corrections. Focused Nextest passed 222/222. Native, visual and formal acceptance and remaining providers remain pending. [Verification](../VALIDATION_LOG.md#radial-relationship-and-appearance-gallery)

## Todo terminal queries and typed style

Todo direct/edit and Links use read-only terminal projections with stock provider ranking and filtering. Exact owner, snapshot and ID guard native host reveal and exact action dispatch. Cross-catalog links require the note and attribution occurs once. Direct edit opens the existing editor. No new mutation routes are introduced.

Designer retains color and opacity and uses typed scalar, offset, alpha and index controls with stock bounds. Discovered fonts use system fallback. Resource modes and enums are validated while unchanged managed resources are preserved. Gallery and fields share exact scope, close, modal and restart admission. The picker rechecks its own token and commits once atomically per gesture.

Reviews cleared corrections and focused verification passed 233/233. Native, visual and formal acceptance remain pending, as do Timer, Missing and Temporary files, work area and other remaining providers. [Verification](../VALIDATION_LOG.md#radial-todo-and-typed-style)

## Timer and Designer work area

Timer pause/resume queries use stock projection and bind activation to the exact live session occurrence and operation. Checked mutation and completion preserve existing ownership and history. Designer restores logical client size and native outer position with DPI-aware geometry, and persists presentation preferences separately from the draft. Pane, section, mode and preview transforms retain ownership gates. Hidden gallery demand is suspended and failed preference writes retain dirty state with bounded retries.

Independent review cleared corrections. Focused verification passed 186/186. Native geometry and interaction, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#radial-timer-and-designer-work-area)

## Missing Items terminal query

An independent asynchronous projection binds unique custom saved external or shortcut rows to the existing editor. Canonical snapshot, query, invocation, configuration and native admission guard the single-use handoff. Missing-origin rows reject absent or expired authority before generic execution. Focused verification passed 70/70 after compilation corrections. Native editor admission, visual and formal acceptance remain pending. Temporary Files and explicit Designer action testing remain open. [Verification](../VALIDATION_LOG.md#radial-missing-items)

## Temporary Files terminal queries

Checked radial projection binds stock rows to invocation and provider authority. Open, create, remove and alias use checked operations. Clear uses the existing Cancel-first review with admission failure propagated. Independent review cleared fail-closed dispatch and clear admission corrections. Focused verification passed 238/238 with expanded access. Native modal, effect/history, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#temporary-files-and-browser-tabs-settings)


## Designer Test utility actions

Explicit Test supports target-free Query Set with the launcher visible, HashOpen and Help. Single-use rendered receipts bind session, generation, selection, candidate and picker. Draft state remains unchanged. ExecuteFirst, contextual, destructive and hidden-launcher routes remain open. Native and visual acceptance remain pending. [Verification](../VALIDATION_LOG.md#designer-test-and-gesture-ordering)

## Designer query and Stopwatch checkpoint

Designer query reveal checks source, configuration and epoch before native presentation and activation. Stale delivery restores prior visibility. Immediate Saved, CachedCommand, Help and Hash Generator first results use checked utility dispatch. Async pending providers, empty fallback, contextual and destructive tests remain open.


## Designer File Search ExecuteFirst

File Search projection captures the baseline epoch, query and visibility before projection, as does Calculator. Checked workspace Start/SetMode uses the exact scoped receipt. Valid empty results retain the existing fallback. Source review cleared corrections. The combined verification and separate stack diagnostic are recorded in the [receipt](../VALIDATION_LOG.md#designer-file-search-and-context-links). Native, visual and formal acceptance remain pending.

## Designer Windows projection and checked actions

Windows projection retains exact native identity. Switch and close recheck source and destination authority, modal and visibility state after projection. Close retains the existing Cancel-first confirmation, and empty results retain the existing fallback. Existing native fake tests provide scoped automated evidence. Independent source review cleared the direct dispatch guards. Other routes and native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#designer-windows-and-dashboard-todo-focus)

## Designer Timer and checked dialog admission

Terminal Pause/Resume retains exact occurrence authority. TimerBare opens the existing dialog through checked admission, with Start/AlarmSet using the checked lane. Stale delivery restores prior visibility and valid empty results retain the existing fallback. List/cancel/rm/stopwatch and other routes remain pending where applicable. Source review cleared corrections. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#designer-timer-and-dashboard-notes-tags)

## Designer Note relationship commands

ExecuteFirst supports Note backlinks and mentions through isolated stock projections. Exact source and selected action are revalidated. Durable mention validation precedes reveal, and rejected checked dispatch restores prior visibility. Query-only mention destinations retain their checked launcher admission. Other commands and native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#designer-note-relationships-and-dashboard-gesture-health)

## Designer Temporary Files

ExecuteFirst uses isolated strict scanning, exact ranked binding and checked dispatch. Clear retains the existing confirmation. Uncertain matching entries cannot establish an empty result. Creation, removal and alias changes remain pending. [Verification](../VALIDATION_LOG.md#designer-temporary-files-and-dashboard-session-volume)

P0.18 direct gesture Execute supports checked shortcut, HTTP(S), document and folder targets. Focused verification passed. Physical gesture replay remains pending.

Designer Timer cancel/remove checks occurrence kind, generation and paused state under lock. Stopwatch uses isolated stock rows and guarded operations. Timer list/show exact row selection remains unsupported. [Verification](../VALIDATION_LOG.md#mouse-gestures-membership-and-designer-timerstopwatch)

## Contextual Test

Contextual Test captures the foreground and pointer before opening, including the actual prior radial LastExternal target. Missing targets and cursor failures reject admission. Checked switch and close use native identity including process birth, exact-target confirmation and one-shot admission. Other contextual shapes and native and visual evidence remain pending. [Verification](../VALIDATION_LOG.md#bookmark-and-folder-membership-and-contextual-designer-test)

## Designer Temporary Files ExecuteFirst

Designer ExecuteFirst supports Temporary Files New, Remove and Alias through checked storage effects. Remove and Alias require exact listed identities. Acknowledged visibility and native authority protect one-shot worker admission and the separate checked effect claim. Stock Clear confirmation is preserved. Unrelated Process queries now return the proven empty projection from the stock grammar. Source review and focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diagram-resize-and-rotate-and-designer-temporary-files)

## Missing membership fence

P0.14/P0.15 independent Missing scans bind the membership epoch through radial and Designer admission. Retired rows and queued prefill cannot open an editor, while existing drafts remain independent. Diagnostic rows remain nonexecutable. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#missing-membership-and-gesture-omni-todo-done)
