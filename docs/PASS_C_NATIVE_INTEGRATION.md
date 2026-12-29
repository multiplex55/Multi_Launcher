# Pass C — native, integration and regression verification

## Mission and entry

Consolidate actual Windows and cross-feature evidence on the current integrated GPUI artifact. Use current [policy](FUNCTIONALITY_FIRST_POLICY.md), STATUS, BLOCKERS, DAILY_DRIVER_READINESS, PARITY_MATRIX, FINAL_ACCEPTANCE and existing receipts. G25 owns integration. Earlier high-risk evidence remains mandatory in A/B; this pass is not permission to defer unsafe work. Do not repeat a previously accepted replay when the changed code/dependencies/artifact applicability does not invalidate it. No fabricated/native proxy pass; unmet requirements stay open. Physical input cannot be substituted with injected input when stock authority intentionally ignores it.

Reference at a68147fa: P0.05 actual cross-window Explorer drop (controller refused outside endpoint), P0.12 physical numpad both Num Lock states, P0.13 hardware F2 mixed DPI, P0.18 physical gesture press/move/release (injected ignored), plus checkbox focus report and earlier transient shutdown handle diagnostic. Retain all newer blockers/checkpoints; no need to replay already verified memberships. A/B progress can coexist with C when independent and one native slot.

## 1. Evidence selection and build economy

For each affected workflow choose existing receipt and validate applicability: same tested contract/production route, dependencies, configuration, data and environment (where relevant); changed implementation of that boundary, fixture mismatch, unsupported runtime or lack of actual prior proof requires focused new checks. Artifact changed does not automatically invalidate every proof, but record why prior evidence still applies; delivery-candidate integrated smoke is required. Record explicitly test kind (static/automated/native/visual/formal), actual command, package/target + filter/count, pass/fail/skip/unrun, artifact source and hash, expected/actual, limits and ownership/cleanup.

- Use one heavy Cargo invocation at a time with the fast-dev cache, locked dependency graph and one stable test EXE. Follow the workstation build parallelism guidance in the [functionality-first policy](FUNCTIONALITY_FIRST_POLICY.md). Use existing helper scripts and Nextest; select target before test filter. Revalidate exact names/targets from current checkout with targeted list/source; examples below are real historical target names from the branch validation strategy, not claims run or universal commands.
- Scope check types/tests per integrated batch, format changed Rust; no arbitrary workspace-wide rewrite to force recompiles. Group compatible 5–10 low-risk increments per link; expensive integrated runs only concrete gate/risk. Keep same candidate through native campaign if inputs don't change. Compile/link and test execution durations separate.
- Current grouped targets (verify Cargo.toml): `--test domain` tests/suites/domain.rs, `--test plugin_queries` tests/suites/plugin_queries.rs, `--test pure` tests/suites/pure.rs; individual focus_visibility, gui_visibility, hide_after_run; table core package multi_launcher_table_core. Case filtering alone may compile unnecessary targets.
- Preserve .config/nextest.toml, scripts/nextest-test-stack.ps1 and target-runner wrapper with Windows RUST_MIN_STACK 4 MiB floor and normalized larger value. Test executable console subsystem and exit forwarding separate from production GUI; keep wrapper and test isolation. Never normalize a stack abort as expected parity failure or use global production hack. Do not change lockfile/profile/config absent concrete need.
- Use nonzero actual tests. Targeted re-run for failing cases; use fresh diagnostic only if new hypothesis. Preserve failed receipts and fix responsible boundary. Full Nextest/workspace and release gate only once at justified integrated final gate per existing final criteria, not every checkpoint. Don't change test assertions solely to pass.

On MUX follow the [measured Windows preset](../dev/README.md#mux-windows-gpui-builds). Use `& .\dev\track_b\mux.ps1 -Filter 'test(settings_calendar_)'` for a focused binary test example. Use `& .\dev\track_b\mux.ps1 -Launcher` when the stable EXE needs updating. Run them serially. Do not request an unrelated integration target to force production EXE creation. A focused binary test builds a test harness and leaves the production EXE untouched.

For other Windows targets the following are illustrative commands. Select only required targets. On MUX use six build jobs and the same process-local fast-dev debug override as the preset for supplemental targets.

```powershell
cargo check --locked --profile fast-dev -p multi_launcher --lib --bin multi_launcher
cargo nextest run --locked --cargo-profile fast-dev -p multi_launcher --test domain -E 'test(command_bus_architecture) | test(file_search_) | test(diff_)'
cargo nextest run --locked --cargo-profile fast-dev -p multi_launcher --test plugin_queries -E 'test(help_plugin::search_returns_help_action)'
cargo nextest run --locked --cargo-profile fast-dev -p multi_launcher --test focus_visibility
cargo nextest run --locked --cargo-profile fast-dev -p multi_launcher --lib -E 'test(clipboard_modify) | test(protected_clipboard)'
cargo nextest run --locked --cargo-profile fast-dev -p multi_launcher_table_core --lib -E 'test(=tests::table_parse_csv_quotes_escaped_quotes_and_embedded_newlines_preserve_strings)'
# Only when fixture source changed or fixture binary missing:
cargo build --locked --profile fast-dev --bin multi_launcher_test_fixture
Get-FileHash target/fast-dev/multi_launcher.exe -Algorithm SHA256
```

Check installed Nextest accepts flags and actual fast-dev profile; use existing dev/test_perf/run.ps1 wrapper when appropriate (inspect current args; `-TargetKind Library -Filter ...` or `-TargetKind Integration -Target plugin_queries -Filter ...`). Do not run all examples. Include changed GPUI production route tests by actual names; confirm relevant egui path tests for shared mutations. Tests involving Windows shared devices run serially; respect configured timeouts, output drain and cleanup. No indefinite polls. If timeout: terminate only owned child/process tree according to existing rules, preserve diagnostics, new bounded attempt only on evidence.

## 2. Native fixture policy

For new or touched test profiles, unset `settings.paste_sequence.next_hotkey` and `settings.paste_sequence.cancel_hotkey` before constructing the app. Preserve production defaults and ordinary error notifications. Use explicit temporary roots and synthetic data. Avoid process-wide current-directory changes when explicit-root APIs exist. Shut down owned services before removing their root. Do not read personal history or clipboard contents in ordinary tests.

Preserve meaningful assertions when moving tests to a canonical owner. Calculation Pad host migration must exercise a real pending decision across dock/popout. Panel inventory must use each surface's actual open and ownership seam. Keep egui adapter tests and add framework-neutral intent and GPUI adapter coverage where the boundary changes. Mock viewport commands cannot establish native GPUI focus.

The real protected-clipboard interoperability test is deliberately ignored. Run it only for an affected boundary with isolated Windows clipboard prerequisites. Its selector is `test(=platform::protected_clipboard::platform::tests::native_reader_interoperates_with_protected_publisher)` with `--run-ignored ignored-only` on the `multi_launcher` library. Keep native UI Load/Reload/Apply/Undo evidence separate. Preserve asynchronous admission/completion, stale-result fences, failed-read drafts, private-marker refusal and Undo.

Use **same built** target/fast-dev/multi_launcher.exe candidate for both `--ui=egui` and `--ui=gpui`. Each run gets a distinct disposable working/data root seeded with equivalent synthetic fixtures, matching theme/DPI/profile/config, not a live user profile. Unset Paste Sequences Next/Cancel shortcuts in app test profiles before construction; production defaults unchanged. Use exact app identity and normal approval flow, never bypass. Stable fixture `target/fast-dev/multi_launcher_test_fixture.exe` for owned windows, e.g.:

```powershell
# Example only; inspect fixture's current CLI and use unique owned title before launch.
target/fast-dev/multi_launcher_test_fixture.exe --window "GPUI owned witness" 100 100 640 480
```

For multiple windows repeat --window "TITLE" X Y WIDTH HEIGHT or use additional instances of same EXE. Titles identify owned target, numbers are outer window bounds. Record build source SHA, executable SHA-256, actual Computer Use app ID, data/fixture identity, matching viewport (1516×937 standard launcher where relevant), display DPI and monitor, window titles and actual operations. Measure windows under same conditions; no assumption about DPI. Keep paired screenshots only where they materially prove layout or native scenario. No personal clipboard, secrets, production data, unknown windows/processes, arbitrary system changes. Restore any controlled endpoint/settings, verify side-effect outputs and cleanup. Log bounded attempts; native slot owner coordinates. Never kill pre-existing/unknown PID because binary is locked.

## 3. Coordinated native campaign

Only one native controller operator at a time. Other independent work may include read-only evidence reconciliation, review, test selector preparation or isolated source correction **outside build-input lock**. Scale independent work dynamically within effective runtime capacity. Table columns group tasks and impose no staffing limits.

| Campaign / order | Exclusive native work | Supporting work A | Supporting work B | Supporting work C |
|---|---|---|---|---|
| C01 P0 core | Launcher, Settings, app/folder/bookmark, focus and frontend selection | Evaluate prior P0 receipts + pending physical scenarios | Prepare targeted input/state regression selectors | Review shared routing, draft/persistence boundaries |
| C02 everyday tools | Clipboard, Notes, MultiManager, Pad, timer/temp | Reconcile fixture data round trips and old evidence | Focused regression selection/check when build slot available | Review host/session/permissions/cleanup |
| C03 file workflows | Scanner/file mutations, Diff/Explorer/Triage with owned fixtures | Expected bytes and stale/negative case inventory | Scoped source/test review | Reconcile receipts against matrix |
| C04 image/automation | Capture/record/draw/OCR plus owned macro/paste/input | Review native authority/cancellation | Prepare supported target/format/fixture checks | Compare old evidence and route applicability |
| C05 remaining | Dashboard, organizer, structured tools, system/browser on owned targets | Dynamic providers and unsupported capability checks | Accessibility/performance measurement plan | Integrated review and final gaps |
| C06 final integration | Reuse stable integrated candidate for both renderers | Scoped regression and existing final acceptance requirements | Evidence and blockers reconciliation | Independent review of integration/changed contracts |

Run native scenarios sequentially under one Windows desktop controller. Reassign agents to remaining evidence and review gaps. No worker starts Cargo while the build slot is occupied. Do not rerun all rows in every campaign. P4 remains out of ordinary C gate; after D tail implementation, apply these same risk gates and relevant final candidate retest.

## 4. High-value verification scenarios

| Scenario | Real evidence required (when affected or pending) |
|---|---|
| Frontend selection/single instance | Bare exe egui default, explicit GPUI and egui, correct already-running/lock acknowledgement, scoped safe restart/persistence, dirty/held native sessions honored, no hidden second renderer. G03 contract. |
| P0 launcher / keyboard | Show via stock hotkey; immediate text entry, query-centered, blank Dashboard/typed results, keyboard-only list/grid Tab/Enter/Escape, physical keypad Num Lock on/off and PgUp/PgDn, Jump; real focus and return. |
| P0 native ingress | Actual Explorer cross-window eligible file/folder/app drop and alias/prefill; variation rejected with no write; mixed DPI physical F2/foreground/current virtual desktop. Missing hardware/controller = pending. |
| Settings and authoring | Same stock routes, common fields and visual structure, Save/Cancel/ack/failed write, exact leaf and unrelated settings preserved, live runtime effect, cold opposite frontend readback. Existing G06 membership proof need not be repeated. |
| Notes/clipboard | Real protected clipboard load/Preview/Apply/Undo and Snippet Run/Copy only isolated. Independent Note editor drafts and correct Dirty Save/Discard/Cancel, exact link/menu, Dock/Pop Out and focus/state. |
| MultiManager/hosts | Window capture/reconnect/placement/current desktop with owned targets, multiple attached tool frames, actual independent native rehost, geometry and keyboard/draft, launcher hidden/restored, no orphans/stale callbacks. |
| Pad/temp/timer | Known scalar/workspace result, exact files/canonical temp, alarm completion and ordinary active controls; clean cancel and readback. |
| Mutations/recovery | Owned synthetic tree, review exact targets and file identity, checked Apply, stale/refused/cancel no writes, Undo/recovery, exact resulting bytes and no unexpected output. Never manipulate user's files. |
| Native capture & recorder | Positive owned target capture/region, actual pixel/output and correct parking/restore; cancel/Stop/Discard, no output on cancel, no lingering hooks or worker. OCR real recognition on synthetic input. |
| Macro/gesture/paste/input | Owned input target, real playback/Stop and suspension, recorder acknowledgement/retirement, ordinary physical gesture press/move/release. No simulated physical success. No radial work until D tail. |
| System/process/endpoint | Exact current identity and authority; refusal/stale/unavailable correct, owned benign target, restore controlled endpoint state. Unavailable monitor/desktop/permission remains pending. |
| Cross-frontend data | On separate matching disposable profiles, write with egui, read GPUI and vice versa after genuine shutdown/restart; preserve schema/IDs/unknowns, exact bytes when intended, no duplicate migration. |
| Integration and accessibility | Command bus/installed routes, actual valid action identity, cross-tool handoffs and menu focus, keyboard-only accessibility/AccessKit names/roles/state/focus, no duplicate nodes, error/async retirement. Preserve working platform behavior. |
| Performance and delivery | Equivalent machine/profile/fixtures; cold/warm startup responsive, query/evaluation/render/input latency, memory and large inputs compared to retained baseline method. Record measured values only; investigate material regressions, not cosmetic microbenchmarking. |

## 5. Exit and evidence record

Update existing VALIDATION_LOG once per shared campaign, CHECKPOINTS if meaningful historical milestone, associated maturity/readiness/matrix rows and BLOCKERS. STATUS holds candidate and exact unresolved checks; no duplicates. A valid prior receipt still applies unless changed contract/environment invalidates it; record rationale. Genuine failed/unrun scenario remains pending with owner and smallest safe next action; continue independent D work. P0 gates and formal acceptance cannot be marked complete with failed pending required evidence. G25 cross-cutting reconciliation requires actual source/route/provider inventory, backend identity, native lifecycle, cross-frontend compatibility and integrated regressions. If full-suite or release gate scheduled at D, list exact outstanding requirement. Clean owned diagnostics after extracting receipts; preserve visual evidence indexes/images and active failures. Commit and push coherent safe changes as policy. Continue D, not a new goal.
