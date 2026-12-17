# Codex Kickstart: complete Multi Launcher GPUI UI parity

The [master goal](CODEX_GOAL_GPUI_UI_PARITY.md) retains complete G00–G26 coverage, including discovered child interfaces, the shared engine, native GPUI Kit frontend and egui fallback. Follow [AGENTS.md](../AGENTS.md) and applicable nested instructions. [EXECUTION.md](plans/gpui-ui-parity/EXECUTION.md) is the operational authority.

## Mandatory startup and resumption

Use the [role-specific recovery procedure](plans/gpui-ui-parity/EXECUTION.md#mandatory-startup-and-resumption) for starts, resumes, compaction, handoffs and interruptions. Resume from [STATUS.md](plans/gpui-ui-parity/STATUS.md) on the existing migration branch. Include the [Windowing contract](plans/gpui-ui-parity/DAILY_DRIVER_WINDOWING.md) for native-interface work. Retain prior discovery and refresh relevant changes only.

## 1. Establish source, authority, and the dedicated branch

This program has already initialized. Preserve the existing checkout and accepted work across all roles. Never recreate the branch on resume.

At first initialization only, establish the configured roles and repository state using the recovery procedure, fetch `origin/master`, record its exact SHA and create the dedicated branch from that SHA when safe. Keep `f7bc610a86bcad1c14b69dce65b1d804df1b7934` as the historical planning reference. Materialize any supplied goal package without overwriting existing files. Record G00-A’s parent, branch, environment, tool versions, source deltas and status. Commit and publish the baseline through the [checkpoint procedure](plans/gpui-ui-parity/EXECUTION.md#verification-and-checkpoints).

Do not implement on master. All goals and agents stay on this same migration branch. A goal boundary does not authorize a branch change.

## 2. Apply the controlling defaults and invariants

The actual binary is `multi_launcher.exe`. Required selections:

~~~powershell
.\multi_launcher.exe                 # egui for an ordinary launch
.\multi_launcher.exe --ui=egui       # explicit fallback
.\multi_launcher.exe --ui=gpui       # explicit GPUI selection
~~~

For this program no selector always resolves to egui, even when the UI remembers that the user previously chose GPUI. A switch action may persist its remembered choice and relaunch with an explicit selector. Do not promote GPUI to the ordinary-launch default, including at completion.

Select before either GUI framework initializes. Keep exactly one frontend, one engine, and intentional service ownership. Preserve existing helper modes, data locks, startup recovery, command arguments and foreground capture. Explicit egui selection while a GPUI instance already owns the data directory must receive a controlled restart or clear actionable response; it must not silently do nothing.

No egui utility windows, hidden egui host, or egui textures in GPUI. No Tauri/webview, JavaScript extension runtime, WebAssembly product, new daemon, or universal widget abstraction. Reuse existing independent Windows facilities where they meet the selected frontend’s contract.

## 3. Finish discovery without stalling in planning

Complete G00’s source/runtime inventory. Inspect all actual construction and routes, including code outside `src/gui/`, plugin `settings_ui` paths, dashboard widgets, context menus, child dialogs, optional features and custom/native overlays. Expand the source candidate list into stable GUI IDs with modes, controls, operations, dependencies and accountable goals.

Create substantive `gui/<id>.md` records and a parity matrix. Mark source-only discoveries and runtime-unconfirmed behavior accurately. The 27 initial goals are coverage families, not a license to omit newly discovered interfaces.

Use bounded parallel read-only investigation when useful. Stop investigating a checkpoint once its owner, scope, invariants and next action are clear. Do not run the complete test suite to “establish a baseline.” Do not convert preparation into months of speculative architecture design.

## 4. Prove the risky foundation early

Prioritize the G01 foundation and run the early probes required by downstream work. Pin official GPUI Kit and matching GPUI dependencies using current primary documentation. Build the actual dual-frontend application, establish event-loop and thread ownership, and verify both startup alternatives.

Probe actual Windows hotkey/focus/show-hide, secondary windows with hidden root, foreground restoration, representative overlays, and DPI/monitor behavior. Record a concrete adaptation or blocker for unsupported behavior. A separate hello-world demo cannot accept this goal.

As dependencies become ready, execute G02–G04 for shared-engine boundaries, selection, restart, data identity, shared presentation components, and the complete Hash Generator pilot. Preserve the working egui path while extracting behavior. Keep outstanding independent native gates recorded and continue eligible work under the Execution Strategy.

## 5. Execute the full product conversion

Use the [goal register](plans/gpui-ui-parity/GOAL_REGISTER.md) and applicable goal packets for coverage, dependencies and ownership. The coordinator selects each coherent package under [EXECUTION.md](plans/gpui-ui-parity/EXECUTION.md). Reuse an approved handoff when it covers the source, invariants, checks and done criteria. Keep the assigned worker through related corrections and verify at the required boundaries. Resolve material findings and continue to the next eligible package after publication.

Include all ordinary, nested, complex and optional GUIs: launcher/Jump Mode, settings/authoring/recovery, file tools, Notes/Markdown/export/print, Clipboard Modify/snippets, JSON/XML/Regex, Calculation Pad and every companion, tables/converters, Diagram Studio, image tools, MkMacro/recording, radial interfaces, automation, native overlays, dashboard/organizers, and system/window tools. All other discovered baseline interfaces are also in scope.

## 6. Protect core behavior and user data

Use the existing typed command infrastructure and real domain owners. A trait implementation with default no-op methods is not command coverage. A backend callable without its controls is not GUI coverage.

Preserve command parsing, search/ranking/navigation, calculations, plugin operations, file safeguards, protected clipboard authority, stale-result rejection, exactly-once side effects, cancellation, visibility revisions, persistence, and recovery. Recent Clipboard Modify and test-runner fixes are part of the inspected baseline and must survive extraction.

Preserve shared canonical data identity and data locations. Separate framework widget memory. Test cross-frontend save/reopen/edit round trips on representative disposable data. Do not use production data or clipboard contents as casual fixtures.

A frontend switch is a controlled restart: resolve unsaved edits and active jobs through the existing save/finish/cancel semantics. Keep fallback usable if GPUI fails before opening a window. Do not promise arbitrary live jobs survive restart.

## 7. Validate proportionately

Apply the relevant [validation requirements](plans/gpui-ui-parity/VALIDATION_STRATEGY.md) and [grouped verification guidance](plans/gpui-ui-parity/EXECUTION_STRATEGY.md#grouped-verification-refinement-and-acceptance). Select affected Cargo targets and meaningful Nextest filters. Reuse existing tests and fixtures, confirm nonzero intended selection, and record actual commands and results.

Keep the current Nextest wrapper/stack policy and disable Paste Sequence Next/Cancel shortcuts in app fixtures before app construction, while preserving production defaults. Use the inspected profiles/helpers only where applicable and revalidate configuration against the execution baseline.

Separate compilation/linking from individual test execution. Do not put a blanket 100-second timeout around Cargo. Use supported runner/test-specific limits and diagnose actual hangs.

No full-suite nextest after every GUI, checkpoint, plan edit, or routine finalization. Broaden only to resolve a named concrete risk, selected shared boundary, or real collateral failure. Native tests and visual inspection are scoped by the GUI’s behavior. Kit headless tests do not prove Windows clipboard, IME, foreground focus, or release packaging.

Before a GPUI route exists, core+egui checks may accept a coherent extraction checkpoint; its GPUI parity remains pending. Compare behavior to the baseline, not merely to the other newly changed frontend.

When later shared changes affect accepted GUIs, reopen only relevant criteria and preserve still-applicable evidence. Do not make every edit trigger a complete regression campaign.

## 8. Maintain honest progress and resumability

Track the stages Not started → Specified → In implementation → Implemented → Validation pending → Accepted; blocked status is separate. Report actual inventory, implemented and accepted counts, parity gaps, native checks pending, core regressions, current goal/checkpoint and tested commit.

A window that opens is not automatically implemented; an implemented GUI is not automatically accepted. No placeholders, Unsupported buttons, TODO routes, suppressed errors or automatic egui handoffs may be counted as complete GPUI parity.

Keep [STATUS.md](plans/gpui-ui-parity/STATUS.md) sufficient for continuation under the [documentation protocol](plans/gpui-ui-parity/DOCUMENTATION_PROTOCOL.md). Update changed facts at meaningful boundaries and before interruption. Reuse linked acceptance and verification records across handoffs.

## 9. Handle real blockers and finish correctly

Fix ordinary compiler/test/UI failures. If a repeated failure supplies no new evidence, stop identical attempts, record diagnosis and the smallest next capability/decision, and continue independent work. Push failures do not block local implementation.

If required native access is unavailable, preserve its verification gap. Do not claim Windows acceptance from a Linux build, headless test, screenshot, or intent to test later. When all independent progress is exhausted, write the current AGENTS-required factual stall report and state exactly what is blocked.

At G25–G26 reconcile every GUI and requirement against the delivered candidate. Run the appropriate focused union and canonical ordinary release build, check both startup choices and fallback, inspect actual assets/window behavior, compare measured performance, and obtain bounded cumulative review. Resolve relevant findings and refresh only affected evidence.

Report full completion only when all mandatory original criteria pass. Explicit user exceptions remain visible as changed scope/coverage. Deliver actual commit/branch/push state, build/run instructions, completed coverage, evidence and limitations. Do not merge to master or publish a release as part of this prompt.

**Resume the recorded active checkpoint on the existing branch. Use G00-A only at first program initialization. Continue until the approved program is complete or a documented blocker prevents all remaining independent work.**
