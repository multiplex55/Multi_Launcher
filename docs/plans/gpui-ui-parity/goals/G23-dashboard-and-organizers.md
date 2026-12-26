# G23 — Dashboard, Calendar, Todo, timers, and activity surfaces

## Dashboard Volume

Volume adds sparse refresh settings, visible per-slot reads, checked master adjustments and read-only process observations. Relative adjustments validate the observed level. Process writes, mute-active and slider interaction remain pending. [Verification](../VALIDATION_LOG.md#designer-missing-and-dashboard-volume)


## System Status widget

System Status uses shared snapshots with per-slot refresh scheduling and typed sparse visibility settings for CPU, memory, disk, network, volume and brightness. Clipboard sampling survives visibility changes. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#designer-todo-and-dashboard-system-status)

## Browser Tabs widget and properties

Browser Tabs owns a scoped plugin per slot. Settings revisions, throttling, checked switch receipts and unique completion leases guard focus, restart, mount and epoch changes. Typed sparse properties preserve unrelated settings. Independent review cleared unique selection lease corrections. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#designer-calculator-and-dashboard-browser-tabs)

**Status: The Toast Log tail, Refresh, Close and OS handoff have scoped acceptance.** The native viewer is paired with the G05-C Help entries. Toast Log geometry and the larger Dashboard and organizer checkpoints remain pending. Execute on the initiative's single branch. Preserve default egui and opt-in native GPUI. [Toast Log evidence](../VALIDATION_LOG.md#g05g23-gpui-file-close-and-toast-log)

## Objective and dependencies

Recreate every dashboard widget and widget-specific settings form, the dashboard editor, Calendar and its children, Todo editors/views, timer/alarm controls, Notification Inbox, Activity, Toast Log, and associated notification presentation. Preserve existing scheduling, reminder, persistence, filtering, and command semantics. Dashboard completion means every registered widget works, not merely the grid shell.

Requires G00–G04 and G05 common routes, hosts, focus, actions, notifications, and settings integration. G06 owns the Settings shell; G23 owns these specialized settings controls. Reuse feature services owned elsewhere for notes, snippets, clipboard, windows, gestures, and system controls; record dependencies on their completed adapters. Follow [REQUIREMENTS](../REQUIREMENTS.md) and [VALIDATION_STRATEGY](../VALIDATION_STRATEGY.md).

## Source seeds and architectural ownership

Baseline: `multiplex55/Multi_Launcher`, `f7bc610a86bcad1c14b69dce65b1d804df1b7934`.

- [Dashboard registry](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/dashboard/widgets/registry.rs), `src/dashboard/dashboard.rs`, and every widget/render/settings implementation under `src/dashboard/widgets/`.
- [Dashboard editor](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/gui/dashboard_editor_dialog.rs).
- [Calendar editor](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/gui/calendar_event_editor.rs), `calendar_event_details.rs`, `calendar_popover.rs`, `calendar_window_host.rs`, and `src/plugins/calendar.rs`.
- [Timer/alarm UI](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/gui/timer_dialog.rs), `todo_dialog.rs`, and `todo_view_dialog.rs`.
- [Notification Inbox](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/gui/notification_inbox_dialog.rs), its runtime, `activity_dialog.rs`, and `toast_log_dialog.rs`.

Existing domain stores, schedulers, caches, notification producers, and service actions remain authoritative. GPUI owns widget/view instances and their presentation state. Replace egui-specific widget factories/settings callbacks with frontend-appropriate adapters while preserving widget keys, configuration, and shared data ownership.

## Per-GUI parity scope

Assign one parity row per registered widget and per settings form. The current registry includes weather_site, plugin_home, command_history, diagnostics, context_links, recent_commands, frequent_commands, gesture_cheat_sheet, gesture_recent, gesture_health, todo, layouts, recent_notes, pinned_commands, pinned_query_results, query_list, timers, clipboard_snippets, clipboard_recent, browser_tabs, calendar, processes, windows, windows_overview, system, system_controls, system_status, now_playing, snippets_favorites, scratchpad, notes_recent, notes_tags, notes_graph, todo_focus, quick_tools, recycle_bin, tempfiles, volume, and stopwatch. Reconcile the registry and other reachable widgets at implementation time.

Dashboard editing includes adding/removing/reordering/configuring widgets, layout spans, selection, preview/list marker correspondence, hover, conflicts, drag behavior, save failures, and docking/pop-out. Session markers must not become persisted widget IDs. Every `settings_ui` callback outside `src/gui` needs explicit GPUI ownership.

Calendar includes day/week/month, navigation, upcoming/overdue, event details/editing, recurrence, snooze, validation, reminders, and cross-tool prefills. Todo includes entry/edit/view, filters/tags/priority, completion, confirmation before clearing, persistence failures, and existing note synchronization. Timers/alarms include duration/date/time fields, keyboard focus, sound selection/preview, Start, running controls, and actual current-local-clock semantics.

Inbox includes search/filter/read/pin/clear, source indicators, related actions/snooze/Create Todo, settings and Windows-capture consent/status. Activity includes filters, safe metadata, owner-tool navigation, cancellations/actions where available, and throttled refresh. Toast Log and transient notifications retain actions, dismissal, and current enablement policy. Preserve separate privacy/retention settings and do not enable Windows notification capture during migration.

## Checkpoints

### G23-A — Inventory registry-driven UI and shared data

**Status: not started.** **Owner:** G23 implementer, existing stores and cache/scheduler owners.

**Work:** enumerate widget descriptors/settings callbacks, organizer children, and notification actions; map GPUI instances to existing data snapshots and intents.

**Invariants:** widget/configuration keys stay compatible; one scheduler/producer exists; opening a widget does not trigger its action.

**Evidence:** registry-to-parity mapping, saved dashboard fixtures, and scoped configuration tests.

**Done:** every reachable dynamic surface is owned, including forms not declared in `src/gui`.

### G23-B — Complete dashboard and editor

**Status: in implementation.** The retained Dashboard, Active Timers and manual Quick Tools passed focused verification. Quick Tools have paired Windows evidence for Jump ordering, separate activation, and checked automatic first-result Search. The checked Dashboard Editor has focused evidence for primary layout editing and Save and paired Windows evidence for compact rows and retained native rehosting. Wider automatic routes, remaining widgets and Properties, and broader editor verification are open. [Dashboard checkpoint](../CHECKPOINTS.md#p101-checked-dashboard-quick-tools-auto-submit) · [Dashboard Editor checkpoint](../CHECKPOINTS.md#p102-compact-dashboard-editor-slot-rows) **Owner:** GPUI widget factories, settings adapters, and dashboard editor.

**Work:** implement every registered widget, settings form, layout/editor interaction, empty/error/loading state, and route into owner tools. Preserve visibility-driven updates and caches.

**Invariants:** resize/drag do not change unrelated settings; duplicate IDs/conflicts remain handled; failed saves retain retryable drafts.

**Evidence:** production-view layout/action tests, settings round trips, and representative dense-dashboard native review.

**Done:** all widgets and settings work; no placeholder or egui renderer remains on GPUI paths.

### G23-C — Complete organizers and activity/notification views

**Status: not started.** **Owner:** GPUI Calendar/Todo/timer/Inbox/Activity adapters.

**Work:** implement all listed parent/child views and settings, preserved clock/recurrence semantics, error recovery, and owner-action navigation.

**Invariants:** drafts do not schedule until committed; deleted events cannot be resurrected by stale editors; timer Start occurs once; safe metadata stays sanitized.

**Evidence:** focused state/clock tests, production-view keyboard interactions, and native reminder/action checks.

**Done:** all organizer and notification rows match existing behavior and persistence.

### G23-D — Close cross-tool and refresh gaps

**Status: not started.** **Owner:** G23 implementer; review targets registry completeness and background ownership.

**Work:** reconcile dynamic forms, monitor/DPI layouts, owner-tool handoffs, hide/reopen, restart state, idle refresh, and affected egui behavior.

**Invariants:** hidden views do not start redundant polling; closing UI does not discard scheduled work; GPUI never opens egui children.

**Evidence:** scoped logs, native captures, registry reconciliation, resource observations, and checkpoint commits.

**Done:** all applicable rows are verified and no unowned dynamic widget remains.

## Focused validation and continuation

Existing targets include `dashboard_config`, `todo_plugin`, `timer_plugin`, `timer_refresh`, and `toast_log`. Actual unit tests include `preview_and_slot_list_share_token_hover_without_editing_config`, `failed_coalesced_save_and_close_keeps_editor_open_and_draft_retryable`, `editor_commit_uses_latest_valid_event_and_rejects_corruption`, `clear_completed_requires_confirmation`, `alarm_preview_and_start_use_the_current_local_clock`, and `visible_refresh_is_throttled_and_closed_refresh_is_inert`. Discover current target filters and run only affected coverage.

Complete this goal only after the registry, child windows, settings, and required native evidence are reconciled. Commit accepted checkpoints, update the ledger, and continue; missing dependent owner-tool functionality remains a tracked blocker. Use the shared validation budget rather than full nextest after each widget.

## Designer query and Stopwatch checkpoint

Stopwatch rows are sorted and display live elapsed time. Pause, Resume and Stop check the exact occurrence and state. Properties support refresh modes and throttling. Native controls, visual and formal acceptance remain pending.


## Context Links checkpoint

Context Links uses shared Note and Todo owners, preserves tag counts, ordering and limits, and fills the exact tag query without execution. Version guards and visibility hooks protect delivery. Source review cleared corrections. Combined verification and the separate stack diagnostic are recorded in the [receipt](../VALIDATION_LOG.md#designer-file-search-and-context-links). Native, visual and formal acceptance remain pending.

## Todo Focus

The widget uses stock normalized selection and preserves legacy configuration. Shared checked Toggle and Open operations retain exact row authority, including query overrides. Typed sparse Properties preserve unrelated settings. Action feedback corrections cleared source review. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#designer-windows-and-dashboard-todo-focus)

## Notes Tags checkpoint

Notes Tags preserves stock case-sensitive tag occurrences and ranking. Typed sparse count and show_counts properties preserve unrelated settings. Version, layout and visibility guard exact query-only links. Independent visible-only state preserves Recent Notes prefetch compatibility. Source review cleared corrections. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#designer-timer-and-dashboard-notes-tags)

## Gesture Health

The dashboard uses shared gesture statistics and bounded visible refresh. Fixed editor destinations use checked admission. Embedded Add collects a cancellable name and checks current mount, native window, visibility and successful snapshot before mutation. Existing and remembered popout Add remain pending, along with native, visual and formal acceptance. [Verification](../VALIDATION_LOG.md#designer-note-relationships-and-dashboard-gesture-health)

## Dashboard session volume

Checked session level and mute controls bind endpoint, session instance and process birth. Duplicate and expired identities reject writes. Unavailable sessions are isolated, and writes use single-use admission and readback. Mute-active, sliders and native acceptance remain pending. [Verification](../VALIDATION_LOG.md#designer-temporary-files-and-dashboard-session-volume)

Volume sliders use per-slot exact endpoint or session identity, local drafts and one-shot checked release with readback. Keyboard adjustments use the same path. Cancellation retires the slider entity and disabled thumbs reject input independently. Native pointer, keyboard and accessibility acceptance remain pending. [Verification](../VALIDATION_LOG.md#saved-gesture-associations-and-volume-sliders)

## Retained Folder Compare navigation and local Inbox clear

Activity can reopen an exact retained Folder comparison after its view closes. Notification Inbox adds explicit local clear by selected source, selected Windows app or all records. Typed session-bound commands, unique confirmation generations and persisted worker outcomes protect local changes. Source review cleared corrections. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#retained-folder-compare-and-local-inbox-clear)

## Retained Calendar parent hosting

Calendar retains its parent session across checked attached and native Pop Out and Dock. Prefills, drafts, reveal and close retain exact mount and host ownership. Independent event child hosting remains pending. Source review and focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#cold-theme-settings-and-calendar-rehosting)

## Calendar independent child hosting

Calendar event editor and details now use independent hosts under the retained parent agenda owner. Exact child mount and occurrence receipts, draft rebinding and guarded admission and retirement preserve current editing and agenda state. Source review and focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#calendar-child-hosting-and-virtual-desktop-move-active)

## Gesture Health Add popup checkpoint

Gesture Health Add now delivers to attached, existing native and cold remembered-popup Gesture Editor destinations. Typed Dashboard source and host receipts, activation epoch, pending visibility checks and clean drafts protect the single name-confirmation operation. Source review and focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diagram-layers-and-gesture-health-add)

## Calculator Quick Tools asynchronous ExecuteFirst

Dashboard Quick Tools can await non-Omni Calculator publication using the exact original source and query receipt. The terminal result uses canonical ranked-first activation. Unsupported and empty results remain in Search for manual action, and stale receipts or programmatic echoes cannot duplicate activation. Source review and focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#manual-connector-routes-and-calculator-quick-tools)

## Terminal Omni Quick Tools

Dashboard Quick Tools can activate the exact current ranked first supported Omni child from a complete installed terminal projection. The issued association basis is revalidated immediately before canonical activation. Provisional Omni arrival remains pending. Source review and focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#connector-point-dragging-and-terminal-omni-quick-tools)

## Cold Omni Quick Tools

Dashboard Quick Tools accepts the exact in-flight Omni app-catalog completion receipt. Expected catalog and result generations, complete unchanged other sources, and the current association and membership basis protect one-shot canonical first-result activation. Other incomplete owners and unsupported first results remain manual. Source review and focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#connector-endpoint-reconnect-and-cold-omni-quick-tools)

## Asynchronous Window Switch Quick Tools

Dashboard Quick Tools awaits the exact Window Search provisional request and accepts only the current terminal rank-zero Switch row through canonical checked activation. Adjacent generation, current owner and exact source receipts protect one-shot execution. Close and unsupported first results remain manual, and stale receipts or matching programmatic echoes cannot repeat activation. Source review and focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#mermaid-viewer-hosting-and-asynchronous-window-switch-quick-tools)

## Asynchronous typed File Search Quick Tools

Dashboard Quick Tools accepts the exact single-flight File Search probe, adjacent terminal generation and typed rank-zero Start or SetMode receipt through canonical activation. Exact source admission and matching programmatic echo handling protect one-shot activation. Unsupported results remain manual. Source review and focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-viewer-and-asynchronous-file-search-quick-tools)

## Asynchronous listed Temporary File Quick Tools

Dashboard Quick Tools accepts the exact single-flight complete Temporary File scan and current rank-zero actual listed Open receipt through canonical checked native activation and history. Ordinary best-effort Search and strict Designer scanning are preserved. Stale source receipts and matching programmatic echoes cannot repeat activation. Source review and focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-presets-and-listed-temporary-file-quick-tools)

## Terminal Process Switch Quick Tools

Dashboard Quick Tools accepts only the current rank-zero checked Process Switch from an exact fresh, complete installed projection with known identities. Canonical native activation revalidates PID birth and uses the existing history path. Unknown or ambiguous candidates, Kill, unsupported first results and cold or refreshing sources remain manual. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-canvas-clipboard-and-terminal-process-switch-quick-tools)

## Favorite Snippets checkpoint

Favorite Snippets retains stock filtering, configured count, order and exact duplicate occurrence. The checked supported actions are named Snippet Run with a current exact alias, literal Clipboard SetText and manual Query Set for stock snippet-query rows, without action arguments. The source and host guard checked activation. Unsupported actions remain displayed and disabled. Wider action parity, native and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#processes-membership-and-favorite-snippets)

## Gesture Cheat Sheet and Recent cards checkpoint

Gesture Cheat Sheet and Recent use stock ordering, configured count, filtering, token formatting and enabled binding indexing. Checked row activation targets the exact retained gesture or binding editor destination, under current source, layout and host receipts. Ambiguous or stale rows are refused. Cheat Sheet toggle remains pending. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#calculator-membership-and-gesture-cheat-sheet-and-recent-cards)

## Gesture Cheat Sheet checkbox checkpoint

Gesture Cheat Sheet checkbox uses the existing shared checked Gesture Editor mutation owner. Exact rendered old gesture and unique identity, current source and layout, host and focus check a one-shot Enabled edit. Checked owner readback settles the mutation and refreshes the current source. Stale or ambiguous gestures remain ineligible. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#window-search-membership-and-gesture-cheat-sheet-checkbox)

## Browser Tabs membership and distinct Notes Recent checkpoint

Browser Tabs Dashboard caches and leases retire with checked membership while busy handoffs are protected. Disabled and hidden cards avoid discovery construction and polling. The distinct Notes Recent card uses stock count and independent display flags over the shared watched note owner, with exact unique note and row receipts and stock HistoryPolicy::Skip when opening the panel. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#browser-tabs-membership-and-distinct-notes-recent)

## Scratchpad checkpoint

Scratchpad now uses retained text drafts, exact storage-path and file-baseline CAS, a single background file lane and hidden debounced saves. IME-safe editing, undo, caret insertion and checked copy retain authority. Failed or retired drafts remain recoverable by exact retry, copy or reviewed discard. Dashboard Editor provides checked typed storage path, refresh mode, refresh and throttle intervals, save debounce and Reset. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#network-membership-and-scratchpad)

## Processes widget checked Switch

The Processes widget retains stock grouping, limits and refresh configuration using the shared process cache. Switch binds the exact projected process and current slot through checked settlement. Dashboard Kill remains disabled pending its checked receipt path. [Verification](../VALIDATION_LOG.md#file-search-membership-and-dashboard-processes)

## Dashboard Process Kill

The Processes widget binds Kill to the exact current projected process birth and shared checked native owner. Successful settlement records shared history. Focused tests use fake effects. Native termination and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diff-membership-and-dashboard-process-kill)

## Window List checked Switch

Window List retains stock grouping and display configuration. Switch checks the exact current row and native identity through the shared activation owner. Close remains disabled pending its separate checked path. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#notes-membership-and-window-list)

## Window Close and Notes Graph

Window List Close uses the shared checked WM_CLOSE post for the exact current native window. Notes Graph uses the shared watched note snapshot and graph engine, retaining surviving layout physics. Checked unique note links open the Dashboard note without history bookkeeping. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#window-close-and-notes-graph)

## Windows Overview

Windows Overview shares window discovery and checked Switch and Close owners with Window List. Each slot retains its own publication and manual refresh authority. Stale results cannot dispatch, and show_close controls Close visibility. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#omni-membership-and-windows-overview)

## Recycle Bin statistics and Refresh

Recycle Bin uses the shared read-only cache and exact refresh ticket with per-slot scheduling. Unavailable data remains distinct from an empty bin. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#calendar-membership-and-recycle-bin)

## Recycle Clean and Now Playing

Recycle Clean uses exact Dashboard confirmation and one-shot checked effect admission. Now Playing supplies the stock Play, Pause, Previous and Next controls and typed visibility settings. Successful actions record history while retaining the launcher query. Focused verification passed with fake effects. Native cleanup, media, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#recycle-clean-and-now-playing)

## Plugin Home Commands

Plugin Home supports typed Query Set command payloads through checked Dashboard delivery. Nonquery commands remain disabled. Search and exact installed chooser routes remain pending. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#media-membership-and-plugin-home-commands)

## System Controls first slice

System Controls displays brightness and power plan read-only and provides checked master level and mute through the shared lane. Configuration editing and remaining effects are pending. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#sysinfo-membership-and-system-controls)

## System Controls power plan and refresh

System Controls adds checked power plan selection with GUID, active-plan validation and readback, including legacy aliases. Typed stock refresh settings are retained. Brightness effect remains pending. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#recycle-membership-and-system-controls-power-plan)

## Shared Dashboard Brightness read-only

Dashboard Brightness uses the shared inventory and pane queue with cancellation for read-only display. All-target Brightness Set remains pending. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#system-membership-and-shared-dashboard-brightness)

## All-monitor Brightness and Diagnostics

System Controls Brightness uses the shared all-target helper with cancellation, partial and unknown outcomes, and readback. Stale Manual state requires refresh. Diagnostics uses retained counts and measured GPUI card construction. FPS and presentation frame timing remain unavailable. Focused verification passed with fake hardware effects. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#all-monitor-brightness-and-dashboard-diagnostics)

## System Actions

The stock System Actions card retains per-slot settings and uses checked typed immediate one-shot effects. Successful settlement preserves the launcher query and records history even when inactive. Focused verification passed with fake effects. Native system actions, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#shell-membership-and-system-actions)

## Layouts Restore

The Layouts card shares the read and health owners and checks the exact snapshot version and path before Restore admission. Focused verification passed without native restore. Configuration and metadata, Dry Run, Edit, rename, import/export and autosave remain pending. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#task-manager-membership-and-layouts-restore)

## Layouts CRUD

The Layouts card uses exact captured bytes and checked shared-flight writes for rename, duplicate, update and revert. Retained drafts preserve IME ownership. Focused verification passed. Delete, import/export, autosave, Dry Run and Edit remain pending. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#ip-membership-and-layouts-crud)

## Layouts auxiliary actions

Layouts adds checked Delete, Dry Run and Edit using retained drafts, confirmation and captured source bytes. File publication preserves no-clobber and partial outcomes. Dry Run reports without restoring windows. Focused verification passed. Import/export and autosave remain pending. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#timestamp-membership-and-layouts-auxiliary-actions)

## Layouts file actions and autosave

Layouts retains typed import choices, autosave and drafts. Export checks destination identity, bytes, aliases and no-clobber publication. Focused verification passed with synthetic data. Native picker ownership and visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#notification-inbox-membership-and-layouts-file-actions)

## Plugin Home Search and chooser

Plugin Home retains allowlisted pure Search projections and an exact filtered installed chooser. Typed Query Set remains the supported delivery. Cold or stateful providers and other effects remain unsupported. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#layout-membership-and-plugin-home-search)

## Timer/Alarm Guided Gesture Open

Exact bare Timer/Alarm Guided Open uses a strict receipt and requests no scheduling. Native, visual and formal acceptance remain pending. Focused verification passed. [Verification](../VALIDATION_LOG.md#exact-timeralarm-guided-gesture-open)
