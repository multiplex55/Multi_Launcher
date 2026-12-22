# G24 — MultiManager and system-control interfaces

**Status: In implementation.** MultiManager has focused evidence for authoring, checked placement and capture, source paths and automatic startup Reconnect. Matched Windows replay and the remaining system tools stay open. [Startup Reconnect checkpoint](../CHECKPOINTS.md#p010-automatic-multimanager-reconnect-on-launcher-load)

Browser Tabs uses an instance-bound cache and checks the supported browser window and tab-strip ancestry before reading metadata. GPUI wires passive completion, filtered Search, Rebuild, confirmed Clear and exact Switch. The same publication owns separate one-shot selection and foreground claims. Focused tests cover instance and row identity, stale and ambiguous tab refusal, case-specific authority and real root publication. Paired discovery and switching in isolated Windows, additional tab-strip layouts and the live provider Settings control remain open. [Browser Tabs validation](../VALIDATION_LOG.md#p217-checked-browser-tabs-search-and-switch)

## Objective and dependencies

Recreate MultiManager and its settings, CPU/process-related views, volume/brightness controls, Hotkey Directory, and specialized system/plugin settings. Preserve saved layout and shell execution integrations and every existing system-action route. Complete the residual system-UI inventory without inventing new interfaces for command-only functions.

Requires G00–G04 and G05 common routes, hosts, focus, confirmations, and service boundaries. G06 owns the Settings shell and ShellCmd authoring UI; G24 owns specialized system settings and shell execution integration. G23 owns dashboard widgets using these services. G22 owns Mouse Settings/coordinate overlay appearance. Resolve overlapping entry points through these owners. Apply [REQUIREMENTS](../REQUIREMENTS.md) and [VALIDATION_STRATEGY](../VALIDATION_STRATEGY.md).

## Actual source seeds and ownership

Baseline: `multiplex55/Multi_Launcher`, `f7bc610a86bcad1c14b69dce65b1d804df1b7934`.

- [MultiManager UI and settings](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/multi_manager/ui.rs), outside `src/gui`; `src/gui/multi_manager_actions.rs` and the remaining `src/multi_manager/` modules.
- [Brightness UI](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/gui/brightness_dialog.rs), `src/brightness_service.rs`, [Volume UI](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/gui/volume_dialog.rs), `volume_data.rs`, and `cpu_list_dialog.rs`.
- [Hotkey Directory](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/gui/hotkey_directory_dialog.rs) and `src/hotkey/directory.rs`.
- [Virtual desktop settings](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/plugins/virtual_desktop.rs), [network settings](https://github.com/multiplex55/Multi_Launcher/blob/f7bc610a86bcad1c14b69dce65b1d804df1b7934/src/plugins/network.rs), `src/plugins/layout.rs`, `layouts_storage.rs`, `processes.rs`, `task_manager.rs`, and `shell.rs`.

Existing Windows/process/audio/display/hotkey/desktop services remain authoritative. GPUI owns controls, snapshots, selections, and user intents. Native APIs and existing command behavior are reused, not reimplemented as UI-specific business logic.

## Per-GUI parity scope

MultiManager includes workspace cards, Add/Rename/Delete/reorder, Save/Reload, HWND snapshots, reconnect status, refresh titles/desktops, Send Home/Move Target, single/multiple capture, recapture, per-window home/target rectangle editing, swaps, ordering/deletion, hotkey editor, virtual-desktop selection, confirmations, status tones, and settings. Preserve distinction from simple saved layouts and the existing bounded explicit reconnect behavior. Geometry and window identity remain validated by existing services.

Volume includes master and process/session rows, current values, drafts, explicit Set/Mute, loading/error/empty states, bounded scrolling, and close/pin behavior. Brightness includes asynchronous monitor discovery, independent row drafts, explicit Set, Refresh, cancellation, unavailable capability, identity loss, and cleanup failures. A stale selected row must not apply to a different monitor. CPU/process displays retain update policy and action availability.

Hotkey Directory includes metadata search/filter/sort, categories/status, conflicts, configured versus acknowledged runtime state, and navigation to exact current owners. Editing routes must revalidate identity/revision before opening macro, radial, gesture, sequence, or Settings editors; directory navigation must not replace an existing draft.

Virtual-desktop settings include launch-discovery timeout and opt-in application auto-switch rules: enabled state, executable/path/title/class matching, target-desktop picker/refresh, add/remove, and failure states. Network settings include refresh and units. Discover remaining reachable system/plugin settings callbacks and assign each explicitly; G06's generic container is not their implementation.

Preserve layout save/load/flags, process actions, OS Task Manager launch, media/system actions, and shell invocation through existing routes. An external Windows utility remains external. Do not manufacture a replacement Task Manager or a layout editor absent from the baseline. Verify G06's ShellCmd UI reaches the unchanged execution service and existing error reporting.

## Checkpoints

### G24-A — Reconcile system surfaces and effect owners

**Status: not started.** **Owner:** G24 implementer and existing Windows service modules.

**Work:** map all listed UI and dynamic settings callbacks; distinguish application views from OS/external actions; establish identity-aware GPUI snapshots/intents.

**Invariants:** no duplicated enumeration/registration service; refresh is not action execution; command-only behavior stays compatible.

**Evidence:** source-to-parity map, settings inventory, and focused service tests.

**Done:** every residual system surface has an explicit owner and no implicit egui callback remains unassigned.

### G24-B — Complete MultiManager and layout integration

**Status: In implementation.** **Owner:** GPUI MultiManager adapters and the existing workspace and runtime services.

**Work:** recreate manager/settings/cards, capture/reconnect flows, geometry, desktop/hotkey children, statuses, confirmations, and saved-layout entry points.

**Invariants:** no spontaneous reconnect loop; stale HWNDs cannot receive unintended actions; cancel preserves committed workspace state.

**Evidence:** focused workspace/action tests and native capture/recapture/reconnect/move with disposable windows.

**Done:** all manager/child/settings operations work through GPUI with compatible persistence.

### G24-C — Complete controls, Directory, and plugin settings

**Status: not started.** **Owner:** GPUI system utility/settings adapters.

**Work:** implement CPU/volume/brightness, Hotkey Directory, virtual-desktop/network settings, remaining inventoried forms, and shell/action integration.

**Invariants:** explicit Set preserves current effect boundaries; stale identities cannot retarget operations; failed enumeration preserves actionable diagnostics.

**Evidence:** production-view tests and bounded native monitor/audio/hotkey-owner navigation checks.

**Done:** all controls, settings, and cross-owner routes meet parity, with no egui substitution.

### G24-D — Verify failure recovery and residual coverage

**Status: not started.** **Owner:** G24 implementer; review focuses on native identity and settings completeness.

**Work:** reconcile the remaining system inventory, unavailable devices/desktops, canceled capture, refresh failures, saved state, egui fallback, and shutdown cleanup.

**Invariants:** no action targets a reused identity; optional services retain their enablement; UI changes do not expand existing execution authority.

**Evidence:** scoped logs, native observations, coverage reconciliation, and checkpoint commits.

**Done:** all assigned system rows and required Windows checks pass.

## Focused validation and continuation

Existing targets include `multi_manager_launcher_actions`, `multi_manager_plugin`, `processes_plugin`, and `window_manager`. Actual tests include `settings_form_auto_shrinks_and_scrolls_to_save_without_mutating_settings`, `brightness_dialog_rows_keep_independent_drafts_until_explicit_set`, `brightness_dialog_refresh_does_not_retarget_a_removed_selection`, `hotkey_directory_ui_revalidates_owner_revision_and_current_edit_target`, and `settings_desktop_dropdown_is_on_demand_not_polled_each_frame`. Discover current compiled filters; run affected subsets and add only meaningful GPUI boundary tests.

Completion requires all owned specialized settings and system surfaces, plus applicable native evidence. Coordinate G25's whole-application reconciliation instead of declaring unowned residual UI out of scope. Record accepted checkpoints and continue; report genuine blockers with preserved work. Full nextest follows the shared validation strategy.

## Browser Tabs settings

G24-C adds scoped Recalculate on each query persistence and Settings navigation. Verified canonical settings are adopted by the live provider after Save. Cancel leaves the draft local. Focused verification passed 238/238 with expanded access. Native switching, live UI and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#temporary-files-and-browser-tabs-settings)

## Virtual Desktop Move Active and Follow

Stock Move Active and Follow search rows bind a stable desktop GUID and the exact captured prior foreground HWND, PID, TID and process birth to the accepted visibility revision. The guarded service evaluates command authority once before movement and validates follow separately. Missing, stale and replaced sources reject effects. Source review and focused verification passed. Native movement, follow and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#calendar-child-hosting-and-virtual-desktop-move-active)

## Processes Enabled membership checkpoint

Processes Enabled uses the exact installed provider identity and checked membership writer. Pending and disabled membership exclude Search, wakes and Quick Tools. Admission and settlement retirement revoke prior process birth and epoch authority. Re-enabling retains the shared runtime and refreshes the query. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#processes-membership-and-favorite-snippets)

## Window Search Enabled membership checkpoint

Window Search Enabled uses effective membership for query, wake, publication, normal and action-sheet Switch and Close, and radial Window Search routes. Retirement clears Search authority and its deferred wake without retiring shared discovery or Virtual Desktop deferred wake. Re-enabling issues a fresh projection. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#window-search-membership-and-gesture-cheat-sheet-checkbox)

## Network Enabled membership checkpoint

Network membership gates current and pending sampling tickets, queued publication and timer wake. Admission and settlement retire the ticket while preserving the shared watcher. Settings adoption remains passive and re-enable needs a fresh visible effective query. Shared NetUnit, Sysinfo and Virtual Desktop remain independent. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#network-membership-and-scratchpad)

## File Search membership and Processes Switch

File Search uses effective membership at query, native activation and radial boundaries. Processes Dashboard Switch reuses the checked process identity and settlement path. Kill remains disabled for Dashboard rows. Native acceptance remains pending. [Verification](../VALIDATION_LOG.md#file-search-membership-and-dashboard-processes)

## Diff membership and Process Kill

Diff membership protects live and busy workspaces and preserves historical Activity folder navigation. Dashboard Process Kill shares checked process birth, authority and successful history settlement. Native termination and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#diff-membership-and-dashboard-process-kill)

## SysInfo Enabled membership

SysInfo transitions retire direct Search projections and exact CPU List mounts and tickets. The aggregate worker and independent Dashboard System Status cache remain retained. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#sysinfo-membership-and-system-controls)

## Dashboard Brightness integration

System Controls shares the all-target Brightness helper and exact inventory and readback checks. Cancellation and partial or unknown outcomes retain their distinct states. Stale Manual state requires refresh. Focused verification used fake hardware. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#all-monitor-brightness-and-dashboard-diagnostics)

## Task Manager Enabled membership

Direct Task Manager Search uses checked membership and retires stale launch authority across transitions. The exact foreground handoff remains guarded. Focused verification passed. Native launch and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#task-manager-membership-and-layouts-restore)

## Layout Enabled membership

Direct Layout Search uses checked membership and fresh mount authority after transitions. Dashboard Layouts remains independent. Focused verification passed. Native and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#layout-membership-and-plugin-home-search)
