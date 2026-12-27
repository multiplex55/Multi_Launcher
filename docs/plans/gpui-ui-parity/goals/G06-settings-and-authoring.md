# G06 — Settings, plugins, action authoring, and recovery

Todo membership uses checked persistence and a shared mutation reservation. Transition epochs revoke stale provider effects while preserving shared Notes and Dashboard data. Focused verification passed 287/287. Native acceptance remains pending. [Verification](../VALIDATION_LOG.md#todo-membership-and-timer-show)


**Status:** GPUI Settings Menu, bare typed entry and retained Autocomplete passed scoped Windows and Rust verification. Live Actions and Feedback, Search Results and typed navigation to mounted controls have focused evidence. Matched replay, remaining controls, child surfaces and the full round trip remain in implementation. [First native Settings save](../gui/settings-main.md#first-native-settings-save) · [Typed Settings checkpoint](../CHECKPOINTS.md#g06-typed-settings-navigation)

Data & Recovery Storage Health now has an attached GPUI view using the canonical scan service. Paired Windows verified direct and bare Search, missing-to-healthy Refresh and title Close against disposable stores. Diagnostics, Backup, restore/reset admission and folder routes retain their own acceptance criteria. [Paired Storage Health](../evidence/visual/data-health/README.md#paired-windows-read-only-health)

The ordinary egui close prerequisite passed native and focused Rust verification. EgUI close saved root geometry while preserving unowned Settings values. GPUI reopened the same profile and the checked reverse restart continued to refuse a failed close write. [G06-D ordinary close evidence](../VALIDATION_LOG.md#g06-d-ordinary-egui-close-preservation)

GPUI Favorites has scoped native and focused evidence for List/Grid prefill, typed Browse, exact-case named drafts, Add/Edit/Remove, compact layout, saved pin, and malformed-store refusal and recovery. The folder and bookmark round trip there covered Favorites records. The App Editor saved catalog, checked Edit/Remove and read-only indexed catalog have Windows evidence. Add/Edit Browse has focused evidence and awaits paired Windows replay. Canonical Folder and Bookmark authoring, Repair, Explorer drop, remaining provider coverage and Data Recovery decisions remain open. [Favorites evidence](../VALIDATION_LOG.md#g06-folder-and-bookmark-favorites-authoring) · [App Editor evidence](../VALIDATION_LOG.md#g06-saved-custom-app-editor-catalog-and-checked-editing) · [Browse checkpoint](../CHECKPOINTS.md#p002-and-g06-checked-app-editor-browse)

**Owner:** G06 settings/authoring implementer, with G02 for persistence and plugin contracts. Use the existing migration branch.

## Objective and dependencies

Provide all configuration and authoring interfaces in GPUI Kit while retaining exactly the same saved data, validation, runtime application, and recovery semantics. The GPUI frontend must let the user configure the whole product, including plugin-specific settings and uncommon options; a reduced settings panel does not satisfy parity.

G00–G04 are prerequisites: inventory, compatible Windows runtime, shared operations, selector/data ownership, and Kit foundation. G05 supplies launcher routes. Feature owners own their specialized plugin controls and child dialogs; this goal owns the settings shell, page registration, embedding, lifecycle, general controls, and explicit evidence handoff. G06 shell acceptance does not depend on every later feature being finished, and cannot accept that feature's controls on its behalf. Full settings parity is reconciled in G25. Follow [REQUIREMENTS.md](../REQUIREMENTS.md), [VALIDATION_STRATEGY.md](../VALIDATION_STRATEGY.md), and the [master goal](../../../CODEX_GOAL_GPUI_UI_PARITY.md).

## Verified source entry points

Existing pinned sources at `f7bc610a86bcad1c14b69dce65b1d804df1b7934` include:

| Responsibility | Existing source |
|---|---|
| General settings | [src/settings_editor.rs](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/settings_editor.rs), `src/settings_editor/{catalog,mapping,render,save,state}.rs`, `src/gui/settings_window_host.rs` |
| Storage and acknowledgement | `src/settings/{model,io,store,utility_dialog_sizes,utility_presentations}.rs`, `src/settings_save.rs`, `src/gui/utility_presentation.rs` |
| Plugins | [src/plugin.rs](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/plugin.rs), `src/plugin_editor.rs`, `src/plugins/settings.rs` |
| Authoring and recovery | `src/actions_editor.rs`, `src/gui/{add_action_dialog,alias_dialog,bookmark_alias_dialog,add_bookmark_dialog,tempfile_alias_dialog,fav_dialog,shell_cmd_dialog,data_recovery_dialog}.rs`, `src/target_repair.rs` |
| Theme and hotkey registration | `src/gui/theme_settings_dialog.rs`, `src/gui/theme/`; `src/gui/hotkey_directory_dialog.rs` is G24's GUI, linked from this shell |

These paths are verified entry points; the full setting/control catalog must come from G00 and local source/runtime inspection, not this abbreviated table.

## Per-GUI scope

Recreate Settings and all categories, editor navigation/footers, validation, save feedback, reset/default and conflict decisions, plugin enablement/capabilities, and action authoring. Include Add Action and its Repair mode, aliases, bookmarks, temporary-file aliases, favorites, shell-command authoring, and confirmations. Include Theme Settings, Data Recovery, and safe-startup diagnostics. G06 owns the Hotkey Directory registration/link only; G24 owns its actual GUI and acceptance.

Feature-specific mouse, gesture, MultiManager, radial, dashboard-widget, or tool settings must appear in the shared inventory with one responsible goal. G06 accepts their shell registration against the approved page contract; their actual controls and end-to-end behavior retain the feature owner's pending status. G00 assigns any otherwise unowned custom plugin settings. Temporary-file content creation belongs to G13; macro bodies and radial authoring belong to their dedicated goals. G06 owns ShellCmd authoring; G24 owns shell runtime integration.

## Bounded checkpoint packets

### A — Define shared edits, persistence, and plugin presentation contracts

**Owner:** G06 with the engine/plugin owner. Map draft → validation → accepted edit → save request → acknowledgement → runtime application. Separate accepted local intent from the latest persisted revision. Identify egui-owned business behavior before moving it to shared operations.

The current `Plugin::settings_ui` accepts `&mut egui::Ui`, and the plugin editor uses egui context and `LauncherApp`. Establish a concrete GPUI presentation route for every affected built-in and supported dynamic plugin; preserve its engine capability and loading lifetime. Do not infer UI compatibility from successful plugin search.

**Invariants:** Unknown/unsupported stored values survive unchanged; failed saves cannot silently replace persisted data or label an unsaved draft as saved. Both frontends use the same data root and formats. **Evidence and acceptance:** Contract/ownership tables and focused old-path persistence checks. **Commit boundary:** Required neutral settings/plugin contracts and egui adaptations.

### B — Recreate Settings, theme, and plugin management

**Owner:** G06 frontend implementer. Build all catalogued controls with Kit, including numeric/text validation, selectors, collection editors, dependent enabled states, descriptions, and errors. Port plugin catalogue selection, capability toggles, and per-plugin settings. Include the frontend preference through G03's existing configuration route without silently changing the development default.

**Invariants:** Tab/focus order and discovery remain familiar; an asynchronous save applies to its originating revision. Theme changes update actual GPUI surfaces and preserve user text scaling. Host movement cannot reset drafts or submit duplicate saves.

**Evidence and acceptance:** Per-category/control mapping, representative invalid/pending/failure cases, and comparison of normalized persisted data. Every plugin callback has a registered GPUI page contract and evidence owner; unfinished specialized controls remain pending in that owner's goal. **Commit boundary:** Complete shared Settings/Plugins shell and generic controls, with unfinished specialized children clearly linked.

### C — Complete action authoring, recovery, and diagnostic children

**Owner:** G06 frontend implementer, using authoritative action/recovery services. Recreate add/edit/remove forms, Add Action's Repair mode, alias validation, favorites ordering, shell fields, confirmations, import/export where present, and Data Recovery decisions. Preserve selection and drafts across external changes. Repair must retain target identity/revision and parent native choosers to the active owner; stale chooser completion cannot repair another target.

**Invariants:** A stale row cannot edit/delete another item. Cancel performs no save. Recovery acts on the reviewed source and retains current safe-startup behavior. Hotkey Directory links preserve G24's route without claiming its admission/effective-state UI accepted here.

**Evidence and acceptance:** Disposable-data demonstrations cover create/edit/cancel/remove, invalid aliases, save failures, repair target changes during chooser use, and recovery decisions. **Commit boundary:** Authoring and diagnostic surfaces with feature-scoped fixes.

### D — Verify cross-frontend configuration round trips

**Owner:** G06 acceptance owner. Open existing settings/data in GPUI, make bounded edits, restart in egui, verify behavior, then perform the reverse. Exercise a settings save while the root is hidden and another save against the newly acknowledged baseline. Check dock/popout geometry and remembered presentation without conflating them with persistent business data.

**Invariants:** Unknown fields remain intact; startup diagnostics do not overwrite damaged inputs with defaults; plugin runtime changes occur once. **Evidence and acceptance:** Before/after data comparisons, selected regression output, and Windows interaction evidence. **Commit boundary:** Final corrections and accepted inventory rows; shared changes invalidate affected prior acceptance.

## Focused validation

Existing entry points include `tests/settings_editor.rs`, `tests/settings_plugin.rs`, and domain cases for theme settings/dialogs. The validation survey verified the inline test `settings_save::tests::hidden_settings_editor_completes_and_a_second_save_uses_the_new_baseline`; list it before selecting it with `--lib`. Discover exact plugin-save, data-recovery, and action-authoring filters from the current source rather than assuming each file is a separate Cargo target. Use small isolated configuration fixtures for migration/opaque-value and save-failure cases. Native settings-host movement, focus, and visible save feedback still require Windows evidence.

## Exit and continuation

Every G06-owned general settings, shell, plugin-management, and authoring row has an implementation and evidence; every specialized setting has a registered page contract and a separate named feature/evidence owner. No plugin UI is silently omitted or drawn with egui inside GPUI. Scoped G06 acceptance does not accept pending specialized pages; those remain open in the global inventory until their feature goals and G25 validate them. All owned data round trips pass the agreed semantics. Continue the feature program and revalidate affected shell/persistence behavior as later tools land.
# Clipboard Modify layout and membership checkpoint

P0.07 adds sparse layout preference editing with stock bounds and size preference handling. P0.14 adds typed Snippets and Clipboard Modify membership, checked persistence and transition guards. Focused tests passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#clipboard-modify-preferences-and-plugin-membership)

P0.14 MultiManager membership uses the checked plugin settings transaction and retires pending hotkey and startup reconnect authority. Focused tests passed. Native hotkey replay remains pending.

## Bookmarks and Folders membership

P0.14 uses retained owner and watcher authority for checked membership. Authoring, drop and repair guard transitions. Off-thread reconciliation refreshes the exact expected state before settlement and preserves the last good projection on malformed data. Omni settings remain independent. Native and visual acceptance remain pending. [Verification](../VALIDATION_LOG.md#bookmark-and-folder-membership-and-contextual-designer-test)

## Cold Theme Settings checkpoint

The checked Theme launcher route follows the remembered Settings popup preference. A typed cold destination retains exact source, entry, focus and visibility authority through the existing Settings transfer, with Theme reveal on the acknowledged native destination and guarded attached rollback. Focused verification passed after interface corrections. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#cold-theme-settings-and-calendar-rehosting)

## Processes Enabled membership checkpoint

P0.14 adds the exact retained Processes provider to the checked membership writer, including implicit-all review and CAS persistence. Pending exclusion and retirement revoke process authority, and re-enabling reuses the shared runtime. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#processes-membership-and-favorite-snippets)

## Calculator Enabled membership checkpoint

P0.14 Calculator Enabled uses the exact retained provider identity, implicit-all review and checked membership CAS. Admission and settlement fence queued work, history authority and Quick Tools while the one active lane drains. A previously accepted history append completes. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#calculator-membership-and-gesture-cheat-sheet-and-recent-cards)

## Window Search Enabled membership checkpoint

P0.14 Window Search uses the exact retained Windows provider, implicit-all review and checked membership CAS. Admission and settlement retire Search rows, requests, action-sheet and Quick Tools authority while retaining the shared Recorder and Virtual Desktop discovery catalog. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#window-search-membership-and-gesture-cheat-sheet-checkbox)

## Browser Tabs Enabled membership checkpoint

P0.14 Browser Tabs uses exact provider identity, implicit-all review and checked membership CAS. Pending exclusion retires Search and Dashboard authority, while busy handoffs and dirty or busy Browser settings block conflicting membership edits. Re-enable admits fresh work when visible. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#browser-tabs-membership-and-distinct-notes-recent)

## Network Enabled membership checkpoint

P0.14 Network Enabled uses the exact retained provider, implicit-all review and checked membership CAS. Pending exclusion and transition retirement fence sample and timer authority without replacing the shared watcher. Settings adoption is passive, and re-enable issues a fresh visible query ticket. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#network-membership-and-scratchpad)

## File Search membership checkpoint

P0.14 adds File Search to the checked membership writer. Live, rehosting and dirty settings surfaces block changes. Admission and settlement retire probe, popup and Quick Tools authority while preserving the active single-flight drain. [Verification](../VALIDATION_LOG.md#file-search-membership-and-dashboard-processes)

## Diff membership checkpoint

P0.14 adds the exact installed Diff provider to checked membership persistence. Live or busy Diff surfaces block changes. The opener and radial projection honor effective membership while retained Activity navigation keeps its workspace receipt. [Verification](../VALIDATION_LOG.md#diff-membership-and-dashboard-process-kill)

## Notes Enabled membership checkpoint

P0.14 adds exact Notes membership through the checked writer. Live or busy note surfaces, pending operations and dirty or busy Notes settings block conflicting transitions. Stale open and removal authority is retired while the shared watcher and Omni inclusion remain independent. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#notes-membership-and-window-list)

## Omni Search Enabled membership checkpoint

P0.06/P0.14 adds checked Omni Search membership. Dirty or busy Omni settings block changes. Admission and settlement retire catalog, projection, Quick Tools and exact effect authority. Re-enable builds fresh authority while direct child providers and shared watchers remain independent. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#omni-membership-and-windows-overview)

## Calendar Enabled membership checkpoint

P0.14 adds checked Calendar membership. Active presentations, native retirement, editors and pending work block changes. The direct membership epoch fences stale Search, pinned and radial receipts. Independent Omni, Dashboard and Date Studio ownership remains intact. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#calendar-membership-and-recycle-bin)

## Media Enabled membership checkpoint

P0.14 adds exact Media membership through the checked writer. Direct Search authority retires across transitions and re-enable requires fresh receipts. Dashboard Now Playing remains independent. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#media-membership-and-plugin-home-commands)

## SysInfo Enabled membership

P0.14 adds exact SysInfo membership through the checked writer. Transitions retire direct aggregate projections and CPU List mounts while retaining the shared worker. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#sysinfo-membership-and-system-controls)

## Recycle Enabled membership

P0.14 adds exact Recycle membership through the checked writer. Transitions retire direct Search review and worker authority while Dashboard Clean remains independently guarded. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#recycle-membership-and-system-controls-power-plan)

## System Enabled membership

P0.14 adds checked System membership for direct Search. Transitions retire pending SystemSearch authority while preserving other system action owners. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#system-membership-and-shared-dashboard-brightness)

## Shell Enabled membership

P0.14 controls the exact installed Shell provider through the checked writer. The editor modal and worker drain block transitions while live. Admission and settlement retire old authority and re-enable requires a fresh editor. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#shell-membership-and-system-actions)

## Task Manager Enabled membership

P0.14 adds checked membership for the exact installed Task Manager provider. Transitions retire direct launch authority and preserve the shared external pending guard. Re-enable requires a fresh Search result. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#task-manager-membership-and-layouts-restore)

## IP Enabled membership

P0.14 controls the exact installed IP provider through the checked writer. Transitions retire direct request and row epochs while retaining the shared cache. Re-enable requires fresh authority. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#ip-membership-and-layouts-crud)

## Timestamp Enabled membership

P0.14 controls the exact installed Timestamp provider through the checked writer. Transitions retire prior direct copy authority. Stock conversion and capability checks remain in place. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#timestamp-membership-and-layouts-auxiliary-actions)

## Notification Inbox Enabled membership

P0.14 controls the exact installed Notification Inbox provider through the checked writer. Live views and accepted writes block membership changes until the exact drain completes. Direct open authority retires across transitions, while timer recording remains independent. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#notification-inbox-membership-and-layouts-file-actions)

## Layout Enabled membership

P0.14 controls the exact installed Layout provider through the checked writer. Transitions retire direct Search mounts and queued authority while preserving the shared Dashboard flight. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#layout-membership-and-plugin-home-search)

## Paste Sequences membership

P0.14 controls the exact installed Paste Sequences provider through checked membership and playback route settlement. Live work blocks changes, definite failures restore the prior state, and uncertain outcomes remain fenced. Re-enable adopts a fresh catalog. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#paste-sequences-membership-and-gesture-omni-launch)

## MkMacro membership

P0.14 controls exact installed MkMacro membership through the checked writer and macro-only route reservation. Live work blocks changes. Definite failures restore the prior route and membership, and uncertain outcomes remain fenced. Cold enable initializes the retained runtime. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#mkmacro-membership-and-gesture-omni-note-and-calendar)

## Missing Enabled membership

P0.14 controls the exact installed Missing provider through the checked writer. Transitions retire direct projection and wake authority, preserving open drafts. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#missing-membership-and-gesture-omni-todo-done)

## Diagram Studio Enabled

Diagram Studio Enabled retains the dirty Settings draft. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#visual-camera-shortcuts-and-diagram-studio-enabled)

## Utility Window Sizes

See the [source coverage for all 111 utility size keys](../gui/settings-main.md#g06-utility-size-coverage).

The shared catalog preserves stock choices and keys. Accepted resets apply immediately and Settings retains stock Retry. Live matched docks and the generic opt-in native path use the catalog. Custom native owners remain pending. Active-drag completion is a no-op after reset. Position-only native reset preserves size, and newer native resize supersedes older work. The initial scoped run passed 244/245. The corrected Notes scroll index passed its exact 1/1 rerun. Specialized native owners and native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#utility-window-sizes-settings)

## Clipboard Modify and Calendar native reset routing

Clipboard Modify and Calendar Event Editor/Details use shared native reset routing with current dynamic child mount and key. Factory sizes are 900 × 640 and 560 × 540 respectively. Other dedicated hosts remain pending. Focused verification passed 12/12. Real native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#clipboard-modify-and-calendar-native-reset-routing)

## Settings and XML dedicated native reset

Settings and XML reset bind the exact current shell and XML owner. Settings uses creation-time factory height, retains its draft, avoids activation and handles pending drag. Other native owners remain pending. Focused verification passed 37/37. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#settings-and-xml-dedicated-native-reset)

## Calculation Pad dedicated native reset

Calculation Pad reset binds the exact current host with separate editor and observer mounts. Factory size is 1080 × 760 with minimum 500 × 380. Reset retains editor, recovery and focus. Focused verification passed 18/18. Native, visual and formal acceptance and other native owners remain pending. [Verification](../VALIDATION_LOG.md#calculation-pad-dedicated-native-reset)

## File Preview live native reset

File Preview reset binds the exact parent, child, current load and host receipt. Both creation paths use 860 × 620 with minimum 320 × 240. Stale transitions and active gesture, position and size precedence are covered by the repair. Focused verification passed 124/124. Native, visual and formal acceptance and other native owners remain pending. [Verification](../VALIDATION_LOG.md#file-preview-live-native-reset)

## Gesture Bind Action and Settings window picker live reset

Gesture Bind Action and the Gesture Settings window picker bind exact lease/epoch, parent and current native host. Reset uses existing factory and minimum sizes, preserves form and focus, and retains unchanged drag through root wake. No live GPUI geometry owner was found for gesture-ignore-window-picker. Separate ignore picker and other native owners remain pending. Focused verification passed 48/48. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#gesture-bind-action-and-settings-window-picker-live-reset)

## Note Editor child forms live native reset

Three exact child kinds bind multi-instance parent, form and observer authority. Siblings drain before shared size resets. Factory size is 460 × 460 with minimum 320 × 220. Draft and focus remain intact. Focused verification passed 138/138. Native, visual and formal acceptance and other owners remain pending. [Verification](../VALIDATION_LOG.md#note-editor-child-forms-live-native-reset)

## Image Viewer native reset

Image Viewer reset binds the exact per-instance key, path and observer. Sibling samples drain before shared reset. Factory size is 620 × 480 with minimum 200 × 160. Focused verification passed 20/20. Native, visual and formal acceptance and remaining owners stay pending. [Verification](../VALIDATION_LOG.md#image-viewer-native-reset)

## Hash Generator native reset

Hash Generator reset covers window sizing through the current native host. Focused verification passed 17/17. Native, visual and formal acceptance and remaining owners are pending. [Verification](../VALIDATION_LOG.md#hash-generator-native-reset)
