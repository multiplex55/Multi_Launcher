# GPUI parity continuation status

## Current continuation

Phase 0 installed on feat/gpui-ui-parity at 0705204c9124f579e791777150533064fbbb5214, verified on GitLab at 2026-12-28 20:31 UTC. Transition base and fetched GitLab tip at 2026-12-28 20:28 UTC were 53f742c0206427b8d25239508e32e7db23acb7b8 (0 ahead, 0 behind). [Archive and original links](../../archive/gpui-functionality-first/2026-12-28-53f742c02/MANIFEST.md). No inherited worker, Cargo or replay owner. Six untracked local runtime files preserved outside the checkpoint.

Pass A, A01.1 Settings. Coordinator owns integration, build and desktop. GitLab verified at 6300ad620281c458be439508da9fc7b591edc132. The [first automated batch](VALIDATION_LOG.md#a011-settings-and-search-activation) and [G06 GPUI membership replay and Settings smoke](VALIDATION_LOG.md#g06-gpui-membership-and-settings-smoke) completed on 92467a897. The fixture was used and the original membership restored. Both owned processes closed. [Dashboard preferences and plugin disclosure](VALIDATION_LOG.md#a011-dashboard-and-grouped-settings) passed focused checks. [Windows replay](VALIDATION_LOG.md#a011-dashboard-windows-replay) verified live blank-query changes through popout and redocking. [Actions and File Search shortcuts](VALIDATION_LOG.md#a011-actions-and-a022-file-search-shortcuts) passed scoped checks including targeted reruns. Recheck visual indicators, grouping, Toast and Debug logging, recovery hover text and keyboard routing on Windows. A01.3 primary routes retained from existing evidence. Dashboard config path, default location and diagnostics remain open under [policy](../../FUNCTIONALITY_FIRST_POLICY.md). Pending checks include save-in-flight activation, popup read retry, Settings accessibility focus and shutdown diagnostics. Remaining membership candidates include Favorites with watcher cold enablement, Recording, Screenshot and Screen Draw. Clipboard History and radial-specific work remain deferred.

P0.05 still needs cross-window Explorer drag evidence because the controller stopped the drag. P0.12 needs a physical numpad with both Num Lock states. P0.13 needs hardware F2 in the mixed-DPI scenario. P0.18 needs physical gesture press, movement and release because injected events are intentionally ignored. See [blockers](BLOCKERS.md) and the [execution gates](../../PASS_C_NATIVE_INTEGRATION.md).

Keep one heavy Cargo process and one native desktop controller. Use the [stable Windows test applications and disposable fixture policy](EXECUTION_DIRECTIVE.md#stable-windows-test-applications) for the next replay.

## MUX migration checkpoint

[Historical continuation](../../archive/gpui-functionality-first/2026-12-28-53f742c02/plans/gpui-ui-parity/STATUS.md#mux-migration-checkpoint) · [Earlier status](../../archive/gpui-functionality-first/2026-12-28-53f742c02/plans/gpui-ui-parity/archive/STATUS-2026-12-17.md)
