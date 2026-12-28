# GPUI parity continuation status

## Current continuation

Phase 0 installed on feat/gpui-ui-parity at 0705204c9124f579e791777150533064fbbb5214, verified on GitLab at 2026-12-28 20:31 UTC. Transition base and fetched GitLab tip at 2026-12-28 20:28 UTC were 53f742c0206427b8d25239508e32e7db23acb7b8 (0 ahead, 0 behind). [Archive and original links](../../archive/gpui-functionality-first/2026-12-28-53f742c02/MANIFEST.md). No inherited worker, Cargo or replay owner. Six untracked local runtime files preserved outside the checkpoint.

Pass A, A01.1 Settings first. Coordinator owns integration, build and desktop. [First batch, 169 focused tests passed](VALIDATION_LOG.md#a011-settings-and-search-activation), covers Search weight and grid controls, Shell retry, ordinary gesture offsets and Search capability activation. Next address Dashboard and plugin disclosure under [policy](../../FUNCTIONALITY_FIRST_POLICY.md). G06 4bd7bcf0c added Link, Mouse, Color Picker, Stopwatch and Pinboard membership. [153 focused tests passed](VALIDATION_LOG.md#g06-pointer-and-session-membership). GPUI rebuild and paired replay pending. Use cargo build --locked --jobs 1 --profile fast-dev --bin multi_launcher.

Use `target/fast-dev/multi_launcher.exe --ui=gpui` with working directory `target/gpui-pointer-members-a68147fa1/gpui` and TEMP/TMP set to its temp directory. The unused seed is SHA-256 `8CDA109C8DBCB97A9B80E9D9A520A662A7F8E633F1F971FA9532F3DF36A35EBB` with Paste Sequence Next and Cancel unset. Follow the [exact stock replay sequence](VALIDATION_LOG.md#g06-pointer-and-session-membership) and match the stock [captures](evidence/visual/plugin-editor/README.md#pointer-and-session-membership). GPUI runtime, native confirmation of the Search save guard and remaining providers remain open. Candidates include Favorites with watcher cold enablement, Clipboard, Recording, Screenshot and Screen Draw. Live operations and full visual and accessibility acceptance remain open.

P0.05 still needs cross-window Explorer drag evidence because the controller stopped the drag. P0.12 needs a physical numpad with both Num Lock states. P0.13 needs hardware F2 in the mixed-DPI scenario. P0.18 needs physical gesture press, movement and release because injected events are intentionally ignored. See [blockers](BLOCKERS.md) and the [execution gates](../../PASS_C_NATIVE_INTEGRATION.md).

All owned replay windows closed. The local Nextest transcript remains at `target/gpui-local-members-aa1ae5a4e/pointer.log`. Settings checkbox focus reporting and the prior transient shutdown handle diagnostic remain open. Keep one heavy Cargo process and one native desktop controller. Use the [stable Windows test applications and disposable fixture policy](EXECUTION_DIRECTIVE.md#stable-windows-test-applications) for the next replay.

## MUX migration checkpoint

[Historical continuation](../../archive/gpui-functionality-first/2026-12-28-53f742c02/plans/gpui-ui-parity/STATUS.md#mux-migration-checkpoint) · [Earlier status](../../archive/gpui-functionality-first/2026-12-28-53f742c02/plans/gpui-ui-parity/archive/STATUS-2026-12-17.md)
