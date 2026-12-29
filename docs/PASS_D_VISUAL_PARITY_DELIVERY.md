# Pass D — egui screen parity, final refinement and GPUI transition

## Mission

The GPUI application should look and behave recognizably like the current egui application, not a redesigned utility catalog. Near-identical structure is a genuine delivery objective, especially Settings. Achieve this efficiently using current egui source, the existing GUI inventory/specs and previously captured reference screens; fix meaningful differences in groups. Earlier A/B deliver functional views with stock organization; D closes remaining visual/presentation gaps and final acceptance. Do not replay completed one-to-one surfaces or prolong the migration to make pixel-level framework rasterization identical.

This packet is the visual/comparison and delivery plan, not a new ledger. [Policy](FUNCTIONALITY_FIRST_POLICY.md) controls. Use existing GUI_INVENTORY.md, GUI_ROUTE_CROSSWALK.md, PARITY_MATRIX.md, gui/*.md, evidence/visual, DESIGN_SYSTEM.md, COMPONENT_MAPPING.md, DAILY_DRIVER_WINDOWING.md and FINAL_ACCEPTANCE.md under docs/plans/gpui-ui-parity/. Use targeted sections. No screenshot-before-implementation requirement.

## 1. Baseline inventory — prepare early during A, not starting from scratch

Preparation at GitLab a68147fa (2026-12-28): 219 individual GUI specifications in gui/, 219 criteria reported by the matrix (distinct concepts), 76 visual-evidence README files, plus the existing GUI_ROUTE_CROSSWALK source snapshot at 98bbc0ccc with 77 Panel registrations, 60 Jump registrations, 110 utility-geometry keys and 91 Windows plugin registrations. Several correspond to the same surface; some runtime/embedded views have no registry entry. These are not counts of visually accepted screens. See exact file ID index at end of this packet; current repository inventories are authoritative.

At Phase 0 or early A:
1. Reuse current GUI_INVENTORY, GUI_ROUTE_CROSSWALK and PARITY_MATRIX rather than new exhaustive screen crawl. Build a **delta** by querying actual egui source registration and owner for any routes changed/discovered since inventory. Follow src/gui/mod.rs Panel, gui/render.rs, gui/command_host.rs, typed command bus, actual active plugin/settings/dashboard registries, Jump and utility-window registries, native overlays, nested controls and dynamically generated plugin surfaces. Reconcile current GPUI production route; state known/unknown/unsupported/deferred.
2. For every nondeferred screen ID and relevant mode/state, use existing source path/entry and existing reference capture; locate current GPUI equivalent and prior visual disposition. Check existing evidence applicability (changed layout or stock source may invalidate only affected comparison). Treat old references as baseline evidence, not proof that current artifact looks identical.
3. Extend only existing GUI_INVENTORY or per-GUI spec for newly discovered screen; use existing PARITY_MATRIX for visual status and exact missing behavior. Add a concise visual queue on affected rows if necessary (existing reference, source SHA, current disposition, next action). No separate 219-row duplicate live tracker; this packet's index is static retrieval aid.
4. Capture missing egui baselines in economical grouped campaigns (one controller, one stable same-artifact binary, matching disposable fixtures and environment). Prioritize Settings, launcher and P0 tools; already matched screens get no new captures unless material change. Reference actual controls and source for rare children and inactive states; don't record every dropdown pixel when same stock structure is known. A real representative capture is still needed where visual evidence is required to claim equivalent.
5. Screen view family, state and action: normal populated content, blank/error/disabled/dirty states when structurally different, normal and compact geometry, attached versus native where egui supports it. Capture meaningful comparative cases, not exhaustive screenshot matrix across every monitor/theme for every dialog. Validate representative theme/density and geometry plus affected cases. This is not a mandatory paired replay before view binding.

## 2. Visual parity rubric — near identical, not a pixel-perfect chase

| Compare | Required outcome |
|---|---|
| Entry and title | Same stock route/menu/command, title and labels; same ordinary window type and supported Dock/Pop Out modes. |
| Composition | Same major regions, control grouping/order, panes/tabs/sections, header/footer/toolbar placement, scrolling and hierarchy. No redesign or changing a floating utility into an inline query panel. |
| Information and actions | Same available meaningful fields, settings, columns, context menu actions/order, selection, checked/disabled/error state, previews and ordinary shortcuts. No inert controls or hidden fallback. |
| Density and scale | Comparable window size and proportions under matched DPI and theme; similar line height, text hierarchy, padding and compactness; native text/controls legible, no unnecessary full-width stacking or oversized buttons. Use common tokens. |
| Interaction | Same keyboard/focus/Tab/Escape/Enter, scroll ownership, input control state and retained drafts, dirty confirmation, geometry/independent hosts; no loss of behavior to achieve cosmetic match. |
| Theme and feedback | Match egui palette, dark/light/custom semantics and density settings via shared settings and native equivalents; preserve actual state/accessibility semantics. Native-renderer antialiasing/caret/widget nuances and small harmless spacing differences are acceptable. |
| Responsive layout | At standard 1516×937 launcher comparison and equivalent stock utility sizes/default compact resize, controls readable/reachable; no clipping, overlap, inaccessible footer or hidden essential action. Compare actual monitor/DPI and mode. |

Disposition recorded in existing matrix: **matched prior evidence applicable**, **structurally matched (new proof)**, **material visual gap**, **pending runtime comparison**, **minor documented framework difference**, or **deferred P4**. Distinguish actual capture/review from source-only match. For a visual gap record what differs (e.g., stacked controls vs stock inline, missing column, reordered section); fix material hierarchy and usability first. Once recognizable near-identical structure and required proof achieved, move on. No pixel-diff percentage acceptance requirement, pixel-by-pixel recreation, arbitrary redesign or repeated screenshots to tune a few pixels. Preserve functionality and verified design. Explicitly document minor tolerance in FINAL_ACCEPTANCE, not a waiver of missing meaningful controls.

## 3. Settings — high visual priority (start during A/B)

Use existing `gui/settings-main.md`, `gui/plugin-editor.md`, `gui/theme-settings.md`, utility-geometry specs, `evidence/visual/settings-main/README.md` and `evidence/visual/plugin-editor/README.md`, and current stock owners (src/plugins/settings.rs, src/gui/command_host.rs, src/gui/settings_window_host.rs and associated controller/settings code discovered in checkout). Previous matched compact ranking/checkbox and footer corrections are valuable; do **not** redo them when still applicable. Current Settings visual structure must match egui as closely as native GPUI permits.

Target stock eight sections per existing spec: Hotkeys, Paste Sequences, Launcher Window & Appearance, Search & Results, Actions/Safety/Feedback, Dashboard, Radial, Plugin Settings. Retain stock section sequence, default expansion and Expand all/Collapse all, owner breadcrumbs, compact inline controls with checked marks and values, Search settings/results page sizing (up to eight results per page per spec), exact field reveal/focus, conditionals/scroll, fixed Save/Restart/Cancel/Pop Out placement and enabled/pending states. Use matching labels and visible status/action placement, no arbitrary new navigation. Radial section/entry location retained where safe; radial-specific controls/runtime unresolved remain explicitly deferred and must not appear to work if not implemented. Do not implement radial-only functionality while high-priority screens incomplete.

Compare ordinary stock and GPUI:
- default attached Settings overview, Hotkeys and expansion order;
- Search & Results compact numeric ranking fields and conditional Grid controls, ordinary exact search target;
- Launcher Window & Appearance position/sizing and utility sizes, common action/feedback/safety controls;
- Plugin Editor filters, installed Enabled/capability controls, child configuration routes and three common plugin settings examples based on actual affected scope;
- Theme child, Data & Recovery, dashboard editor, Hotkey Directory and relevant ordinary Mouse Settings. Existing dedicated evidence covers many scenarios; capture only missing materially different structure.
- Matching compact attached/native dimensions and fixed footer, Save/Cancel and rehost retained draft without focus stealing. Correct real settings behavior; don't reopen G06 membership work from scratch.

Close the material Settings visual gaps as an early independent layout batch if functional primary work elsewhere is ready; not a global A blocker. Use one shared form row/section primitive where it actually fits repeated stock patterns; avoid introducing generic layout abstraction for one case. Verify known GPUI checkbox focus diagnostic separately; never trade accessibility for checkbox appearance.

## 4. Dynamic visual batches (after relevant functional work)

Schedule useful independent visual comparisons and disjoint changes across waves up to effective runtime capacity. Table columns group related work. Freeze or coordinate shared layout primitives/theme changes before dependent packages. One root/host owner at a time; no concurrent write overlap. One native controller with grouped capture list. Other agents inspect references or implement disjoint views after current build input lock released. Coordinator integrates and reviews consolidated visual deltas. Use same candidate for comparable images and same synthetic data; reuse existing captures when appropriate. If exact current matched layout already evidenced, skip and free slot.

| Wave | 1 | 2 | 3 | 4 |
|---|---|---|---|---|
| D01 P0 early | Settings, theme, plugin editor/authoring and data | Launcher/search/action sheet/menus/Jump, dashboard blank-state | Notes/Markdown, Clipboard Modify/Snippets | Pad, MultiManager, timers/temp files, windowing |
| D02 P1 | File Search/Preview/Favorites/Hash and common file reports | JSON/XML/Regex editor panes | Screenshot/Crop/OCR/Color/QR | Dashboard Editor/widgets, Calendar/Todo |
| D03 P2 | Batch Rename/Search Replace | Diff/Explorer/transfer dialogs | Automation macro/paste/Hot Folder | Activity/notification/system/window/browser views |
| D04 P3 | Table/CSV/conversions/Date/Random | Diagram/Markdown companions | Screen Draw/Pinboard/Recorder/Image Compare | Remaining specialized controls and real dynamic/optional plugin settings |
| D05 disposition | Review visual queue, unaffected prior evidence | Native comparison for material remaining gaps | Accessibility/layout regression checks | Integrated release readiness and remaining nondeferred issues |
| D06 P4 tail (only after ordinary scope) | Clipboard History | Radial runtime and safe native lifecycle | Radial designer and dependent child dialogs (only after shared owner stable) | Radial-specific mouse integrations/asset/skin/preview resources (serialize shared paths) |

D01 should not be held until all A/B/C work ends; pull in early high-priority view structure and reassign agents to ready lanes. D02–D05 may move across packages to keep concurrency and avoid redundant work. D06 low priority only after independent higher-priority coverage/near-identical screens and necessary verification exhausted; don't place radial implementation on critical path to first ordinary daily-driver build. The ordinary click-visualization/mouse-effects overlay is not itself deferred merely because it shares mouse infrastructure; defer only radial-specific effects. A shared gesture/hook change solely serving P0 ordinary gestures is allowed when required and should not expand into a radial project. P4 is deferred, not removed. If user accepts daily-driver early, distinguish that from formal full delivery and do not claim original parity.

## 5. Deferred low-priority tail, not Pass E

After ordinary A–D scope is implemented and relevant proof obtained (or independent higher-priority work is exhausted on genuine blockers), work through current P4 criteria using existing G13/G20 and GUI specs:
- Clipboard History: preserve existing checked history/filters/actions; complete remaining meaningful stock native clipboard behaviors, configuration and visual structure only after ordinary clipboard/snippet functions, never use personal history.
- Radial runtime: use stock radial model/store/native authority and actual stock routes, input and lifetime. No duplicate hook, no simulated physical proof, no hidden egui. Only then independent designer, submenu placement/cell properties, dirty/review/delete confirmations, asset/skin selection, import/export/preview and radial-specific mouse gestures/effects. Check actual dependencies and serialize shared store/runtime edits. Avoid prematurely rewriting other valid gesture UI. Preserve saved radial data and ordinary unrelated settings.
- Apply the same A primary, B behavior, C risk/native and D near-identical structure requirements in miniature. Track all original P4 criteria. No automatic stage 5, no deletion of rows, no treating deferred as passed. User may transition earlier with known gaps; original full acceptance stays open until low-priority scope completes or explicitly waived by user.

## 6. G26 delivery: daily-driver candidate vs final acceptance

Daily-driver readiness candidate requires ordinary daily-driver P0 actual evidence, nondeferred primary routes, common operation correctness, major screens near-identical, current integration safe, and explicit remaining P4/secondary/native gaps. If a required P0 physical scenario still pending, call it a candidate with known limitation rather than declaring readiness accepted; offer smallest next check. Final acceptance is stronger: apply every existing FINAL_ACCEPTANCE row to actual final tree, including P4 and optional/dynamic scope except any user-explicitly waived criteria. No self-generated waiver.

1. Resolve material open nondeferred behaviors/visual defects, reconcile real scope with G00–G26, GUI inventory, provider and P0 gates and existing criteria. Do not claim 100% from rows or screenshots.
2. Verify coherent native GPUI Kit, one authoritative core, both choices in actual release artifact, bare launch egui and explicit egui/GPUI, fallback independent from broken GPUI UI, proper restart/single-instance and shutdown, preserved egui and stock data round-trips, shared operations, relevant Windows input/host behavior, accessibility and measured material performance. G25 and final integration checks in C apply to the actual release candidate. Reuse valid prior receipts; run targeted revalidation of changed boundaries and final cross-feature smoke. Use existing project release/packaging requirements, locked dependencies and user's low-impact build settings (one cargo job/no unauthorized LTO settings changes); full acceptance suite at final justified gate, not per-screen. Do not change profile or release defaults solely to speed testing.
3. Build actual packaged release via current project's documented path; inspect actual outputs, run relevant checks, record profile, SHA, file hash, commands/results/counts, machine/DPI/fixture, remaining limitations. Confirm both selectors and same canonical data on controlled test roots. Do not make GPUI default without new explicit permission: user may launch GPUI explicitly now. Preserve egui default/fallback.
4. Update FINAL_ACCEPTANCE row-by-row with evidence/pending/deferred/explicit exception, maturity and readiness under their original stage rules, affected GUI/matrix, BLOCKERS, STATUS and concise user-facing run/recovery instructions. Record near-identical structural definition and harmless framework visual tolerances; no functionality waiver inferred. No unresolved known severe regression in published candidate.
5. Final coherent commits/push to verified GitLab as policy; report exact local and remote SHAs, branch, artifact path/hash and how to launch explicit GPUI vs recover via egui, remaining risk and follow-up. Clean disposable fixtures/logs after receipts (not saved evidence). Do not force push, change remotes, merge main, remove egui, or switch default without explicit authorization.

## 7. Preparation screen ID lookup (static, not status)

These are all 219 gui/*.md filenames without extension at preparation ref. Read actual specs only for affected surfaces. Use existing canonical inventory, crosswalk, and matrix to track statuses, runtime-only children, mode variants and new screens. The list is a retrieval seed, not an instruction to re-capture 219 screens or assume visually accepted.
### P4 deferred — Clipboard History, radial-specific (17)

`clipboard-history`, `plugin-settings-clipboard`, `radial-add-to-menu`, `radial-asset-picker`, `radial-cell-properties`, `radial-delete-impact`, `radial-delete-ring`, `radial-designer`, `radial-import-export`, `radial-preview`, `radial-resolve-populated-cells`, `radial-runtime`, `radial-scope-change-guard`, `radial-skin-editor`, `radial-submenu-placement`, `radial-unsaved-cell-properties`, `radial-unsaved-changes`.

### Settings and recovery (24)

`data-recovery-confirmation`, `data-recovery`, `hotkey-directory`, `mouse-settings`, `plugin-editor`, `plugin-settings-browser-tabs`, `plugin-settings-calculator`, `plugin-settings-clipboard-modify`, `plugin-settings-color-picker`, `plugin-settings-diff`, `plugin-settings-dynamic-library`, `plugin-settings-file-search`, `plugin-settings-history`, `plugin-settings-mkmacro`, `plugin-settings-mouse-gestures`, `plugin-settings-network`, `plugin-settings-note`, `plugin-settings-omni-search`, `plugin-settings-screenshot`, `plugin-settings-shell`, `plugin-settings-stopwatch`, `plugin-settings-virtual-desktop`, `settings-main`, `theme-settings`.

### Launcher, actions and authoring (14)

`actions-editor`, `add-action`, `add-bookmark`, `alias-editor`, `bookmark-alias-editor`, `command-help`, `favorites-editor`, `jump-mode-overlay`, `launcher-action-confirmation`, `launcher-result-context-menu`, `launcher`, `quick-help`, `toast-history`, `universal-action-sheet`.

### Dashboard and widgets (43)

`dashboard-editor`, `dashboard-remove-slot-confirmation`, `dashboard-reset-widget-confirmation`, `dashboard-widget-browser_tabs`, `dashboard-widget-calendar`, `dashboard-widget-clipboard_recent`, `dashboard-widget-clipboard_snippets`, `dashboard-widget-command_history`, `dashboard-widget-context_links`, `dashboard-widget-diagnostics`, `dashboard-widget-frequent_commands`, `dashboard-widget-gesture_cheat_sheet`, `dashboard-widget-gesture_health`, `dashboard-widget-gesture_recent`, `dashboard-widget-layouts`, `dashboard-widget-notes_graph`, `dashboard-widget-notes_recent`, `dashboard-widget-notes_tags`, `dashboard-widget-now_playing`, `dashboard-widget-pinned_commands`, `dashboard-widget-pinned_query_results`, `dashboard-widget-plugin_home`, `dashboard-widget-processes`, `dashboard-widget-query_list`, `dashboard-widget-quick_tools`, `dashboard-widget-recent_commands`, `dashboard-widget-recent_notes`, `dashboard-widget-recycle_bin`, `dashboard-widget-scratchpad`, `dashboard-widget-snippets_favorites`, `dashboard-widget-stopwatch`, `dashboard-widget-system`, `dashboard-widget-system_controls`, `dashboard-widget-system_status`, `dashboard-widget-tempfiles`, `dashboard-widget-timers`, `dashboard-widget-todo`, `dashboard-widget-todo_focus`, `dashboard-widget-volume`, `dashboard-widget-weather_site`, `dashboard-widget-windows`, `dashboard-widget-windows_overview`, `dashboard`.

### Notes, clipboard and editors (17)

`clipboard-modify`, `markdown-print`, `markdown-studio`, `note-close-decision`, `note-custom-table-builder`, `note-editor`, `note-graph`, `note-insert-link`, `note-link-new`, `note-plain-link-conversion`, `note-save-conflict`, `note-template-delete`, `note-templates`, `quick-notes`, `snippet-prompt`, `snippets`, `unused-note-assets`.

### Pad, MultiManager, temp and timer (11)

`calculation-pad-charts`, `calculation-pad-dependencies`, `calculation-pad-reference`, `calculation-pad-sensitivity`, `calculation-pad`, `create-tempfile`, `multi-manager-settings`, `multi-manager`, `tempfile-alias-editor`, `timer-completion`, `timer-manager`.

### File and transfer tools (22)

`batch-rename-confirm`, `batch-rename-undo-confirm`, `batch-rename`, `diff-comparison-rules`, `diff-folder-operation-preview`, `diff-folder-rules`, `diff-text-input`, `diff-unsaved-comparison`, `diff`, `downloads-triage`, `duplicate-finder`, `explorer-tabs-saved-folders`, `explorer-tabs`, `file-lock`, `file-operations-center`, `file-preview`, `file-search`, `folder-size`, `hash-generator`, `search-replace-confirm`, `search-replace`, `zip-extractor`.

### Organizers (7)

`activity-center`, `calendar-event-details`, `calendar-event-editor`, `calendar`, `notification-inbox`, `todo-list`, `todo-view`.

### Automation and ordinary mouse (31)

`coordinate-overlay`, `gesture-ignore-window-picker`, `hot-folder-manager`, `hot-folder-target-picker`, `legacy-macros`, `mkmacro-action-catalog`, `mkmacro-action-editor`, `mkmacro-help`, `mkmacro-launcher-picker`, `mkmacro-package-export`, `mkmacro-package-import`, `mkmacro-parameter-prompt`, `mkmacro-recording-annotation`, `mkmacro-recording-review`, `mkmacro-reference-crop`, `mkmacro-reference-overwrite`, `mkmacro-reference-save`, `mkmacro-runtime-prompt`, `mkmacro-step-search`, `mkmacro-template-save`, `mkmacro-templates`, `mkmacro-window-picker`, `mkmacro`, `mouse-effects-overlay`, `mouse-gesture-bind-action`, `mouse-gesture-hint-overlay`, `mouse-gesture-settings`, `mouse-gesture-trail-overlay`, `mouse-gesture-window-picker`, `mouse-gestures`, `paste-sequences`.

### Capture and images (17)

`image-comparison`, `image-crop-editor`, `image-pin`, `image-viewer`, `ocr-results`, `ocr-selection`, `pin-capture-feedback`, `pinboard`, `qr-generator`, `screen-color-picker`, `screen-draw-canvas`, `screen-draw-toolbar`, `screen-recorder-controller`, `screen-recorder-setup`, `screenshot-countdown`, `screenshot-editor`, `screenshot-region-selection`.

### Structured and calculation tools (12)

`convert`, `date-time-studio`, `diagram-studio`, `diagram-viewer`, `json-utility`, `password-generator`, `programmer-inspector-label-replace`, `programmer-inspector`, `regex-tester`, `table-utility`, `xml-toolkit-overwrite`, `xml-toolkit`.

### System and native controls (4)

`brightness`, `cpu-list`, `shell-command-editor`, `volume`.

