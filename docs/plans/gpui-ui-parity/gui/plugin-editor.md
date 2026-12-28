# Plugin Editor

G06 owns `plugin-editor`. File → Apps → Edit Plugins and accepted Settings search open the retained Plugin Editor. It can dock or pop out with the same session.

| Criterion | Source-backed behavior |
| --- | --- |
| PLUGIN-EDITOR-01 | Preserve current provider and capability filters, exact origin/epoch and catalog revision, and selection acknowledgement. Checkbox changes automatically queue the exact selection slice. Reject stale candidates without affecting unrelated settings. |

Select `newer_committed_plugin_selection_invalidates_staged_candidate`, `plugin_selection_intent_preserves_latest_other_settings_and_plugin_settings` and `hosted_plugin_native_filter_rejects_discarded_input_and_keeps_draft`.

`G06-EGUI-PLUGIN-APP-EDITORS` verifies the File menu route and retained editor. `G06-EGUI-PLUGIN-SELECTION-GPUI-SEARCH` verifies exact Settings Search navigation, a committed Hash Generator plugin change, the editor's own filter, and GPUI Search consuming the saved selection. `G06-EGUI-HASH-CAPABILITY-GPUI-SEARCH` verifies a separate capability edit with Hash still enabled. GPUI Search honored it and the dedicated Hash shortcut remained usable. Paired Windows replay verified distinct installed Enabled and Search destinations, filter handling, unavailable results, and exact focus in attached and fresh or existing native windows. [Matched visual evidence](../evidence/visual/plugin-editor/README.md#matched-attached-reveal-and-existing-native-focus)

## First GPUI Search capability checkpoint

Open a retained docked editor from File → Apps → Edit Plugins. Project installed GPUI providers and their Search capability from the existing catalog. Keep a filter and current provider identity. The passive stock catalog preserves the complete built-in membership set. GPUI's installed catalog remains narrower. Date Arithmetic, Base Convert, Unit Convert, all six installed stock Web providers, History, Temporary Files, and Timers and Alarms have checked Enabled controls alongside Search for profiles without configured plugin directories. The first disable reviews conversion to an explicit list. The canonical writer changes only membership and applies an exact acknowledgement to live Search. Full membership remains open. Google's Search control governs explicit lowercase `g <terms>`, while Enabled governs its cached shortcut. [Stateless membership fixture](../CHECKPOINTS.md#p014-checked-membership-for-stateless-search-providers) · [Web membership checkpoint](../CHECKPOINTS.md#p014-checked-membership-for-stock-web-search) · [History, Temporary Files and Timer membership](../CHECKPOINTS.md#p014-checked-membership-for-history-temporary-files-and-timers)

Use the canonical Settings writer to check the selected provider's current effective Search value. An omitted entry inherits Search. An explicit empty entry disables it. Save only the selected provider's capability change and preserve other providers, sibling capabilities, opaque Settings values and the exact global membership setting. The egui editor needs the same sparse-map semantics on display and mutation so reading one committed GPUI change cannot materialize unrelated entries.

Allow one pending change across the editor. Keep the restart permit until the registered worker and matching acknowledgement settle. Apply the committed map and refresh the current Search projection on success. Report stale input and store errors through the retained editor. Rebuilding Search must retire stale results and actions while preserving the direct Hash shortcut.

Use scoped fast-dev checks, one focused Nextest batch and one Windows artifact with both Paste Sequence shortcuts unset. Exercise the actual menu, filter, disable and re-enable a provider, explicit Google capability refusal, direct Hash shortcut and matched egui readback. Complete catalog membership editing, additional provider-specific controls and formal visual acceptance remain tracked by PLUGIN-EDITOR-01.

Hash Generator now supports checked Enabled membership alongside its independent Search capability. Matched Windows replay verified canonical membership and live provider updates, explicit shortcut access, and the existing retained Hash window. [Hash membership evidence](../evidence/visual/plugin-editor/README.md)

GPUI now opens the retained Plugin Editor in an independent floating attachment. Windows replay covered menu entry, Filter input, checked membership, moving and resizing alongside Hash, repeated open, exact Close focus and shared keyboard resize. [Floating attachment evidence](../evidence/visual/plugin-editor/README.md#gpui-floating-plugin-settings)

GPUI Plugin Settings supports checked native Pop Out and Dock with retained filter text, caret, undo, membership and presentation. Windows verified native Reload and Save while the launcher stayed hidden, exact Dock return, retained native Close/reopen and ordinary and restart retirement. The matched stock form provides the reference for the native geometry and core controls. [Native Plugin Settings evidence](../evidence/visual/plugin-editor/README.md#gpui-native-plugin-settings)

## Processes Enabled membership checkpoint

Processes Enabled uses the exact retained installed provider identity, implicit-all review and checked membership CAS. Pending exclusion and admission and settlement retirement revoke Process Search and effect authority. Re-enabling retains the shared runtime. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#processes-membership-and-favorite-snippets)

## Calculator Enabled membership checkpoint

Calculator Enabled uses the exact retained provider and checked membership writer. Initial, queued and terminal Search obey effective membership. Queued/history/Quick Tools authority retires while the one active lane drains, including any previously accepted history append. Calculation Pad and DropCalc remain independent. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#calculator-membership-and-gesture-cheat-sheet-and-recent-cards)

## Window Search Enabled membership checkpoint

Checked Windows provider membership uses the existing implicit-all review and CAS writer. Pending and disabled membership fence Window Search, action-sheet and radial Window Search receipts. Admission and settlement retire Search and Quick Tools authority and Search-only deferred wake, retaining shared discovery and Virtual Desktop deferred wake. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#window-search-membership-and-gesture-cheat-sheet-checkbox)

## Browser Tabs Enabled membership checkpoint

Browser Tabs Enabled uses the exact retained provider and checked membership writer. Pending exclusion retires Search session and review and independent Dashboard cache and action authority. Busy handoffs and dirty or busy Browser settings block conflicting membership edits. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#browser-tabs-membership-and-distinct-notes-recent)

## Network Enabled membership checkpoint

Network Enabled uses the exact retained provider and checked membership writer. Pending exclusion and admission and settlement retirement fence sampling, publication and timer authority while retaining the existing watcher. Dirty or busy Network Settings block conflicting membership edits. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#network-membership-and-scratchpad)

## File Search membership

The checked File Search Enabled control refuses changes while its utility or settings are live or dirty. Probe and popup authority retire across admission and settlement. [Verification](../VALIDATION_LOG.md#file-search-membership-and-dashboard-processes)

## Diff membership

The checked Diff Enabled control refuses changes while the workspace or its operations remain active. Effective membership gates the opener and radial publication. [Verification](../VALIDATION_LOG.md#diff-membership-and-dashboard-process-kill)

## Media Enabled membership checkpoint

The exact installed Media provider uses checked membership persistence. Transitions retire direct Search authority while Dashboard Now Playing remains independent. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#media-membership-and-plugin-home-commands)

## SysInfo Enabled membership

The checked writer controls the exact installed SysInfo provider. Transitions retire direct Search and CPU List authority without replacing the aggregate worker. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#sysinfo-membership-and-system-controls)

## Recycle Enabled membership

The checked writer controls the exact installed Recycle provider. Transitions retire direct Search authority while Dashboard Clean remains independently guarded. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#recycle-membership-and-system-controls-power-plan)

## System Enabled membership

The checked writer controls direct System Search membership and retires pending SystemSearch authority across transitions. Other system action owners remain independent. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#system-membership-and-shared-dashboard-brightness)

## Shell Enabled membership

The checked writer controls the exact installed Shell provider. A live editor or draining worker blocks membership changes. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#shell-membership-and-system-actions)

## Task Manager Enabled membership

The checked writer controls the exact installed Task Manager provider. Transitions retire stale direct Search authority. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#task-manager-membership-and-layouts-restore)

## IP Enabled membership

The checked writer controls the exact installed IP provider. Transitions retire stale request and copy authority while retaining the shared cache. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#ip-membership-and-layouts-crud)

## Timestamp Enabled membership

The checked writer controls the exact installed Timestamp provider and retires prior direct copy authority across transitions. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#timestamp-membership-and-layouts-auxiliary-actions)

## Notification Inbox Enabled membership

The checked writer controls the exact installed Inbox provider. A live view or draining accepted write blocks changes. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#notification-inbox-membership-and-layouts-file-actions)

## Layout Enabled membership

The checked writer controls direct Layout Search and retires prior mounts across transitions. Dashboard Layouts remains independent. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#layout-membership-and-plugin-home-search)

## Todo membership and rehost

Settings search reveals the exact Todo membership row through Dock and Pop Out. GPUI refuses a membership change while View Todos is open and refreshes the unchanged query after a successful change. Manual filtering stays intact across hosts. UI Automation focus readback remains open. [Evidence](../VALIDATION_LOG.md#g06-p014-todo-membership-baseline)

## MultiManager Enabled

Typed Settings navigation reaches the exact MultiManager checkbox in either host. Paired Windows verified toggling and preserved workspace and binding bytes. GPUI refreshes the unchanged query immediately and retains the target on remembered native reopen. UI Automation still reports Filter rather than the checkbox. [Evidence](../VALIDATION_LOG.md#g06-p014-multimanager-enabled-baseline)

## MultiManager capabilities

Paired Windows verified exact workspace_manager, window_manager and hotkeys settings targets. All three can be off while inherited Search remains and offers the same commands. Disabled membership makes the capability controls inert and reveals the required Enabled setting. Runtime effects and accessibility focus readback remain open. [Evidence](../VALIDATION_LOG.md#g06-p014-multimanager-capabilities-stock-baseline)

## Folders and Hot Folder capabilities

Paired Windows verified the exact full-path, file-watch and automation targets and rehost retention. Folders updates path visibility on the unchanged query. Disabled membership makes capability controls inert. Hot Folder retains inherited Search with both visible capabilities off. Paired Windows also verified that explicit Pause survives disabling and reenabling Hot Folder with zero rules. Reopening showed Resume in each frontend. Stock required a query edit to refresh the opener. Resume and rule activity remain open. [Paused replay](../VALIDATION_LOG.md#g06-p014-hot-folder-paused-membership-replay) [Evidence](../VALIDATION_LOG.md#g06-p014-folders-and-hot-folder-capabilities-stock-baseline)

## Document utility membership

Paired Windows verified exact JSON, XML, Regex, Table and CSV membership through Settings and cold reopen. GPUI refreshed the unchanged query immediately. Table and CSV toggled independently. The replay did not execute the openers or exercise open drafts. [Evidence](../VALIDATION_LOG.md#g06-p014-document-utility-membership-stock-baseline)

## Help, Activity and Markdown Studio membership

Paired Windows verified the exact Settings targets and disabled and restored membership for all three providers. GPUI refreshed unchanged queries immediately. Cold readback matched disk and preserved Diagram Studio. No opener ran. UI Automation focus readback remains open. [Evidence](../VALIDATION_LOG.md#g06-p014-help-activity-and-markdown-studio-membership-stock-baseline)
