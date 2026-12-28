# GPUI parity continuation status

## Current continuation

Phase 0 installed on feat/gpui-ui-parity at 0705204c9124f579e791777150533064fbbb5214, verified on GitLab at 2026-12-28 20:31 UTC. Transition base and fetched GitLab tip at 2026-12-28 20:28 UTC were 53f742c0206427b8d25239508e32e7db23acb7b8 (0 ahead, 0 behind). [Archive and original links](../../archive/gpui-functionality-first/2026-12-28-53f742c02/MANIFEST.md). No inherited worker, Cargo or replay owner. Six untracked local runtime files preserved outside the checkpoint.

Pass A, A01.1 Settings. Coordinator owns integration, build and desktop. GitLab verified at 92467a897f79592e0a5be5c7c572bb153e408b05 after the [first automated batch](VALIDATION_LOG.md#a011-settings-and-search-activation). [G06 GPUI membership replay and Settings smoke](VALIDATION_LOG.md#g06-gpui-membership-and-settings-smoke) completed on that executable. The fixture was used and the original membership restored. Both owned processes closed. [Dashboard preferences and plugin disclosure](VALIDATION_LOG.md#a011-dashboard-and-grouped-settings) passed focused checks. Rebuild the stable executable and verify grouped Settings, Dashboard persistence, search and rehosting before native acceptance. Dashboard config path, default location and diagnostics remain open under [policy](../../FUNCTIONALITY_FIRST_POLICY.md). Pending checks include save-in-flight activation, popup read retry, Settings accessibility focus and shutdown diagnostics. Remaining membership candidates include Favorites with watcher cold enablement, Recording, Screenshot and Screen Draw. Clipboard History and radial-specific work remain deferred.

P0.05 still needs cross-window Explorer drag evidence because the controller stopped the drag. P0.12 needs a physical numpad with both Num Lock states. P0.13 needs hardware F2 in the mixed-DPI scenario. P0.18 needs physical gesture press, movement and release because injected events are intentionally ignored. See [blockers](BLOCKERS.md) and the [execution gates](../../PASS_C_NATIVE_INTEGRATION.md).

Keep one heavy Cargo process and one native desktop controller. Use the [stable Windows test applications and disposable fixture policy](EXECUTION_DIRECTIVE.md#stable-windows-test-applications) for the next replay.

## MUX migration checkpoint

[Historical continuation](../../archive/gpui-functionality-first/2026-12-28-53f742c02/plans/gpui-ui-parity/STATUS.md#mux-migration-checkpoint) · [Earlier status](../../archive/gpui-functionality-first/2026-12-28-53f742c02/plans/gpui-ui-parity/archive/STATUS-2026-12-17.md)
