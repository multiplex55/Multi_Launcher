# Post-parity engineering backlog

These proposals need separate authorization after parity. They do not change the
[migration gates](FUNCTIONALITY_FIRST_POLICY.md) or the [continuation record](plans/gpui-ui-parity/STATUS.md).
The source baseline is `ab39cca72`. The existing [core contracts](plans/gpui-ui-parity/CORE_CONTRACTS.md)
remain the reference for ownership. Complexity and risk below are estimates.

## 1. Measure what changes together

**Build invalidation · measured baseline, proposed experiment · low complexity and risk.**
The [MUX receipts](../dev/README.md#mux-measurements-on-2026-12-29) put a warm
launcher diagnostic edit at 32.77–32.88 s with about 5.5 s linking. One edited
binary Nextest run took 52.40 s including a 10.38 s link and 0.291 s executing
tests. A different warm build with two dirty units took 546.19 s. These workloads
cannot establish a speedup from splitting crates. The library in `src/lib.rs`
owns egui and services. The binary in `src/main.rs` owns GPUI and consumes that
library. [build.rs](../build.rs) already tracks the RC and ICO explicitly and
sets the Windows launcher stack reserve.

Use the existing MUX preset and one build at a time. Compare repeated edits
in `src/gpui_frontend/settings_actions.rs`, an egui renderer and a shared
service. Separate dirty units, build time, final link, memory and test time.
Keep a fresh build and an unchanged invocation as distinct controls. Only
investigate earlier type erasure in `src/gpui_frontend/settings_editor/jump.rs`
if code generation data implicates repeated generic wrappers. Verify allocations,
layout, focus and hint behavior before retaining any change. The benefit would
be a smaller incremental rebuild. The cost of those wrappers is **hypothetical**.

**Test targets · source-confirmed · medium complexity and risk.** In
[Cargo.toml](../Cargo.toml), integration targets, the library and the launcher
can each require their own test executable. Visibility tests and
`tests/suites/pure.rs` include `tests/support/mock_ctx.rs`. Inventory actual
linked units for the selected suites before grouping compatible visibility
tests. Compare executable count and wall time and preserve selectors, case counts,
working-directory isolation and environment guards. Check whether Criterion and
GPUI test support enter the relevant dependency graph before moving benchmarks.
Repeated declarations alone do not prove duplicate compilation. Keep the
`src/startup_catalog.rs` scanner-injection tests intact.

## 2. Establish behavioral comparisons before moving code

| Source-confirmed opportunity | Proposed check and benefit | Dependencies, complexity and regression risk |
|---|---|---|
| Entry points in `src/commands/parser.rs`, `src/gpui_frontend.rs` and `src/gpui_frontend/saved_query.rs` independently admit actions. | Feed real provider rows to both frontends. Compare mouse, Enter, saved direct, `query:` and `queryexec:` where supported. Assert destination, arguments, final query and exactly one effect. Disabled, stale and malformed cases must dispatch nothing. This catches routes that admit a row but never execute it. | Low complexity and risk. Use shared fixture builders and fake effect sinks. Keep focus and menu policy in each UI. |
| Component tests in `src/gpui_frontend/quick_notes.rs` and `settings_navigation/measured.rs` have rendered geometry. Some Calendar tests use focus handles alone. | Use Kit windows and `VisualTestContext` for compact and normal layouts. Exercise clicks, scroll reveal, close and keyboard focus, then type into the target. Compare resulting values to egui. Check accessible names and enabled states separately from the actual input recipient. | Medium complexity and risk. Requires an initialized Kit root and deterministic viewport. Accessibility focus alone can misidentify the recipient in attached panels. |
| `src/gpui_frontend/utility_mount.rs` and `utility_host.rs` separate mount identity, window transfer and retirement. | Exercise delayed activation, changed visibility, replaced owner, rollback, held keys and stale completion as deterministic event sequences. Check draft and Undo retention, empty effect logs and no duplicate retirement. | Medium complexity, high risk of unrealistic mocks. Model Windows activation notification separately from the foreground HWND. Pair with real Pop Out, Dock and close replay. |
| `src/replace_executor.rs`, `src/gui/search_replace_dialog.rs` and `src/gpui_frontend/search_replace.rs` distinguish persisted transactions from transient results differently. | Share a tested receipt projection. An early refusal with an existing ID must leave Restore or Recover available. Check cancelled retry, stale Applied after Restored, cold reload and exact backup bytes in disposable directories. This reduces divergence in recovery visibility. | Medium complexity, high data-integrity risk. Preserve durable owner and schema. Reconcile the GPUI correction with egui before extracting anything. |

Keep native verification for actual HWND activation and teardown, cross-window
drag, mixed DPI, physical keys and gestures, native pickers, clipboard ownership,
Windows file replacement and external launches. Automated tests can reduce
repeated setup and cover refusal paths. They cannot confer native acceptance.

## 3. Extract small static crates only where the measurements support it

The current workspace has the application and
[multi_launcher_table_core](../crates/multi_launcher_table_core/Cargo.toml).
[table_utility.rs](../src/table_utility.rs) preserves imports while the core
depends on CSV and JSON libraries. Use that pattern for the first experiment.
The proposed graph below points from consumer to dependency. Names other than
the existing table crate are provisional.

~~~text
launcher composition root
  ├─ egui adapter / GPUI adapter → sessions and command contracts
  ├─ built-in registry → plugin families → neutral contracts
  │    ├─ text tools → regex core, multi_launcher_table_core
  │    ├─ Calendar and Omni → Notes + Todo domain
  │    └─ saved Apps, Folders, Bookmarks and Favorites → catalog contracts
  ├─ settings, recovery and plugin stores → persistence primitives
  └─ Windows adapters → platform interfaces and XML engine
~~~

| Sequence and source evidence | Boundary and expected benefit | Dependencies, complexity, risk and verification |
|---|---|---|
| 1. Regex. `src/regex_tester/{engine,model,policy,session,explanation,visualization}.rs` share compilation, limit and evaluation helpers. | Keep sibling helpers together, leave presets and history publication above the core. Build and test pattern evaluation independently. | Medium complexity and risk. Preserve old public paths. Compare errors, limits, Unicode substitutions, test cases and cancellation, then repeat the edit timings from section 1. |
| 2. Persistence. `src/common/atomic_file.rs` and `persistence.rs` provide typed loading, replacement and backups. `src/persistence/catalog.rs` imports concrete records. | Extract primitives together only if multiple consumers need them. Settings envelopes, catalog, migrations, journals and transaction ownership remain above the new crate. | Medium complexity, high risk. Require Windows locked-file, retry, backup naming, checked stale write, recovery and unknown-field round trips. Keep typed error identity. |
| 3. Windows XML. `src/xml_toolkit_engine.rs` already exchanges owned values with a COM worker. `src/xml_toolkit_session.rs` tests also depend on egui state. | Separate engine tests and isolate COM dependencies. Keep the worker in-process initially. | High complexity and risk. Resolve internal tree builders and path validators, separate UI fixtures and test stale documents, limits, COM thread affinity and shutdown. |
| 4. Registry. `src/plugin.rs` defines traits, registers built-ins and exposes `settings_ui(egui::Ui)`. `src/plugins/note.rs` and `todo.rs` share live data. `src/commands/model.rs` imports concrete plugin payloads. | Separate neutral identifiers and contracts from registration and UI callbacks. Keep Notes and Todo together initially. Group saved-action families by catalog ownership. Avoid moving the entire command bus into a low-level crate. | High complexity and risk. Require domain seams first. Check provider IDs, membership, aliases, serialized payloads, initialization count, cross-links and independent family tests. |
| 5. Frontends. `src/settings/model.rs` imports `gui::Panel`, `src/gui/mod.rs` consumes settings and GPUI uses panel identity and stack behavior. `src/main.rs` selects the frontend. | Move stable identities and selection policy into neutral contracts before considering separate GPUI-only and egui-only builds. Retain both by default. | High complexity and compatibility risk. Depends on registry inversion. Test both single-frontend builds and default startup, prior settings, restart and fallback. These are source-level cycles within today's package, not existing Cargo cycles. |

**Optional isolation · hypothetical · high complexity and risk.** No measured
case currently warrants a DLL or another process. Consider a worker only for
a demonstrated crash or memory boundary in XML or another computational engine.
First measure startup, serialization, cancellation and recovery under forced
worker exit. Consider a DLL only if independent deployment or repeated linking
cost survives the static pilot. Require an explicit versioned interface, trusted
loading location and lifetime tests. Keep native input, capture, handles and
write authorization with their current owners.

## 4. Reuse UI controls and measure resource lifetimes

| Finding and evidence | Proposed improvement and expected benefit | Verification, dependencies and risk |
|---|---|---|
| Source-confirmed. `src/gpui_frontend/zip_extractor/create.rs` has a bounded tooltip, while `layout.rs` truncates other paths. `scoped_jump.rs` already owns hint geometry and repeated keys. | Reuse the tooltip for clipped archive names. Use existing measured wrappers and Kit validated transfers for compatible fields. Pilot `vendor/gpui-base/src/toolbar.rs` or `number_input.rs` only for ordinary controls. Reduce repeated layout and focus logic. | Low to medium complexity and risk. Test long Unicode names, keyboard access, menus, composition, clipped targets and history. Do not replace priority scrubbing or editor shortcuts without behavior tests. |
| Source-confirmed startup work, latency hypothetical. GPUI constructs Rename and Replace before the root opens. `search_replace.rs` reads receipts and starts a worker. `src/replace_executor.rs` blocks on receive. | Measure first editable input, journal read, thread count and first use. Consider starting the worker on demand while retaining recovery discovery and admission checks. | Medium complexity and risk. Compare cold and warm startup with empty, large and interrupted journals. Idle CPU cost is unproven. |
| Source-confirmed retention, cost hypothetical. `src/gpui_frontend/indexed_applications.rs` retains raw and eligible actions plus metadata. `src/gpui_frontend.rs` can rebuild the indexed tail during saved-action changes. | Measure peak allocation, private bytes, retained capacity and edit latency during refresh, saved edits and disable. Consider shared immutable records only if duplication dominates. | Medium complexity and risk. Preserve generation authority, eligibility, ranking and stale-launch rejection. |
| Source-confirmed sequential native retirement in `src/gpui_frontend.rs`. Earlier [shutdown receipts](plans/gpui-ui-parity/VALIDATION_LOG.md#gpui-shutdown-drainage-and-calculation-pad-recovery-baseline) include successful drains. Delays from multiple stalled windows are hypothetical. | Measure per-window and total quit latency, unresolved identities and USER/GDI counts over repeated cycles. If delays accumulate, evaluate issuing removals together and checking identities under a shared deadline. | Medium complexity, high risk. Keep failed retirement visible and restart guarded. Test late callbacks and reused handles. No leak is established. |
| Source-confirmed effect boundaries in `src/gpui_frontend/external_launch.rs` and `src/common/atomic_file.rs`. Clipboard, launches and writes have different last-moment checks. | Build a common refusal test matrix around existing injected backends. Revoke ownership after selection and before execution. Assert zero effects, no retry after failure and a surfaced error. | Medium complexity, high risk if guards are generalized incorrectly. Keep native authority local. Verify isolated clipboard and controlled launch scenarios separately. |
