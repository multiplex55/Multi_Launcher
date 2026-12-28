# Pass A — primary functionality across all 91 built-in providers

**Mission:** expose the existing egui primary workflows to native GPUI on the same shared backend. Not a new goal nor a full visual/secondary closeout. Read [policy](FUNCTIONALITY_FIRST_POLICY.md) and use current [STATUS](plans/gpui-ui-parity/STATUS.md). Original goal owners and evidence in the [Plugin Maturity Register](plans/gpui-ui-parity/PLUGIN_MATURITY_REGISTER.md), [Goal Register](plans/gpui-ui-parity/GOAL_REGISTER.md), [GUI inventory](plans/gpui-ui-parity/GUI_INVENTORY.md), [readiness](plans/gpui-ui-parity/DAILY_DRIVER_READINESS.md) and [matrix](plans/gpui-ui-parity/PARITY_MATRIX.md) are authoritative. Preparation: GitLab [a68147fa](https://gitlab.com/Multiplex55/multi_launcher/-/commit/a68147fa1f7f6321a90c99291e67b592ec7316d3), 2026-12-28; no source/test executions were performed while preparing this packet.

## 1. Entry and exit

- Phase 0 committed or safely preserved; no dirty work loss; current branch and G06 exact remaining installed provider coverage reconciled from latest source. Latest G06 proves membership for Settings, Keys, Random, Data, Brightness, Volume, Explorer Tabs and legacy Macros, not their live operations. Do not rerun membership just to count functionality.
- 91 Windows built-ins (89 elsewhere), at reference: 13 Stage 1, 51 Stage 2, 27 Stage 3. Stages describe historical maturity, not A completion. 19 P0 workflows, 15 functional at reference. Counts may change; reconcile real source, current register and recent commits. Don't reset or promote.
- A is a breadth-first gate: every nondeferred provider has a real accessible primary workflow with stock results/effects, canonical ownership, focused verification and immediate risk-based native proof where required. A provider whose existing evidence already satisfies this gate is retained, not reimplemented/retested. A source-only or native-blocked row remains explicitly pending; continue other work. Native evidence that isn't required for safe implementation is queued for C. P4 rows are tracked deferred, not passed; 89 non-P4 built-ins at reference. Cross-cutting P0 workflows and dynamic/optional providers are not represented as separate built-in IDs and still require coverage.
- First implementation should recognize egui layout, labels, controls, states and window modes. No custom redesign. Use source and existing captures; fix gross mismatch during initial implementation, especially Settings. Don't require screenshot scoring for every binding. Pass B/D address remaining material differences.
- Reuse stock shared command bus, domain services, native engine, session/state and tests. No new engine APIs unless actual missing boundary; maintain egui callers and regression tests.

## 2. Four-agent dispatch rules

The following queue has seven groups of up to four independent ownership **candidates**, each provider listed once. Group/slot is a stable dispatch label, not a strict barrier or evidence of file-level independence. Coordinator checks actual owned paths and prior evidence before dispatch. A lane containing many retained providers is a cheap delta triage, not a full audit. Dispatch only necessary code/verification. Split oversized lanes, reuse idle slots for next ready work. Prioritize P0, then P1 (pull A04/1 and A06/1 ahead of P2/P3 when ready), then P2/P3; P4 never blocks ordinary scope. Work that shares file/root, service, test fixture or build/native input must be owned by one worker or serialized. Coordinator handles root wiring in one integration slice, all Git, one heavy Cargo and one native controller. Review/verification count in four subagent cap. No implementation during compilation that changes inputs.

Before handoff: state provider ID(s), underlying stock operation, existing evidence to preserve, exact missing primary use, GPUI view path, exclusive write paths, read-only dependencies, unchanged behavior, safety checks, one or more selectors and next pending evidence. Default bulk_implementer where pattern established; complex roles only where risk warrants. Worker replies with actual diff paths, reused owner, focused test candidate/count, blockers; coordinator reviews integrated diff and verifies. Use 5–10 compatible low-risk increments per expensive linked build when feasible, not 5–10 complex providers. When a native scenario is blocked, progress isolated static work or other groups.

**Disposition legend (proposed, verify current evidence):**
- **R** retain/check delta only; do not replace known-working implementation. If current source reveals an actual missing primary workflow, recategorize.
- **D** likely implementation delta; check existing source/evidence before writing. Complete only required primary functionality. 
- **V** native/effect proof likely missing; bind code only if actual functional gap, otherwise use existing implementation and queue necessary proof.
- **F** deferred low priority, no active A implementation. 

Use the register's existing exact stages and priorities below; long "working" summaries derive from its committed route field, not independent runtime verification. Exact A targets are new proposed scope. A stage/membership is never alone proof. Current source supersedes snapshot.

### A01.1 — Settings/recovery

Primary Settings routes and actual live controls; compare structure now. App repair and recovery must be guarded.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `settings` | G03/G06 · P0.14 · 2 → 3 | Typed navigation, canonical live writes, Launcher Window placement, Preserve command after run, destructive-action confirmation and checked membership for three stateless tools, six stock Web providers, History, Temporary Files, and Timers and Alarms | **D** — Complete actual common live fields, authoring, and membership leftovers only; P0 match stock Settings structure now; don't re-toggle providers already verified. |
| `data` | G06 · P0.14 secondary · 2 → 2 | Exact `data` and `data health` routes | **D** — Keep Health/Diagnostics/Backups and checked backup/folder/copy; expose ordinary recovery actions only with stock confirmation, readback and safe fixture. |
| `missing` | G06 · P0.02 · 3 | Stock asynchronous `check missing` and checked Edit and Repair for one exact missing saved app | **R** — Keep checked scan/Edit/Repair for saved app; exercise only missing ordinary target type. |

### A01.2 — Clipboard

Use canonical clipboard service and retained windows; isolate native effects.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `clipboard_modify` | G13 · P0.07 · 2 → 3 | Real load, Preview, Copy/Apply, Undo, templates, named-Apply visibility and checked configuration Open and Reload | **V** — Retain Load/Preview/Apply/Copy/Undo/templates; prove protected real clipboard path in isolation if not applicable from prior proof. |
| `snippets` | G13 · P0.08 · 2 | Canonical CRUD/Search and prompt Run/Copy, remembered hosts and read-only Preview | **V** — Keep CRUD/Search/Preview, parameters and Run/Copy; obtain isolated native publication proof. |

### A01.3 — Notes/organizers

Retain proven editors and ordinary active list/management; fix only actual primary gap.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `notes` | G12 · P0.09 · 3 | Checked Quick Notes, Search/Open, typed New/Save, daily-note templates, direct Search Remove, editor modes, formatting, internal links, Find, task activation, persisted folds, Open Externally, Outline navigation and reordering, and live Outline settings | **R** — Preserve ordinary open/create/edit/save, context menus, dirty decisions, keyboard, Quick Notes. |
| `markdown_studio` | G12 · P0.09 · 3 | Exact standalone Search, retained Edit, Preview and Split | **R** — Preserve real Edit/Preview/Split and owned dirty Save/Open. Add primary publication route only if stock normal workflow requires it. |
| `tempfile` | G13 · P0.16 · 3 | Retained Create, checked list, exact file and directory Open, Alias, Remove and bulk Clear | **R** — Retain Create, alias/open/remove/clear, canonical persistence; source-confirm normal edit path. |
| `timer` | G23 · P0.17 · 3 | Retained Timer and Alarm authoring, typed creation, active rows, Pause, Resume, checked Cancel, alarm restore and completion | **R** — Keep typed creation, active controls, cancel, restored alarm and completion; don't redo existing rehost. |

### A01.4 — Launcher core

Retain checked search, canonical authoring; coordinator integrates root dispatch only.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `history` | G05 · P0.01 · 3 | Stock `hi [filter]`, checked saved-target replay and exact checked `hi clear` | **R** — Keep checked history replay and clear; add only ordinary saved-target gap. |
| `help` | G05 · P0.01 · 3 | Typed Help navigation, shared filtering and read-only provider catalog | **R** — Retain typed Help, filtering and correct catalog; no design rewrite. |
| `folders` | G05/G06 · P0.03 · 3 | Watched Search, checked open, canonical Add, Set Alias and reviewed Remove | **R** — Retain search/open, add/alias/remove/repair, same canonical store; no repeated Windows replay. |
| `bookmarks` | G05/G06 · P0.04 · 3 | Watched Search, checked Open, Add, Set Alias and reviewed Remove | **R** — Retain search/open/Add/Alias/Remove with URL semantics and exact store. |
| `omni_search` | G05 · P0.06 · 3 | Checked saved and indexed apps, Folders, Bookmarks, Notes, Todo completion, Calendar commands and live category Settings | **R** — Keep six-category search/execute and live Settings; preserve category filtering. |

### A02.1 — Window manager and native hosts

Current desktop restoration; native host changes serialized.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `MultiManager` | G24 · P0.10 · 3 | Checked workspace and per-window layout authoring, Reconnect, Save HWND Snapshot, Restore Bindings, current-desktop Home/Target, Send All Home, capture and Workspace/Bindings path Settings | **R** — Retain ordinary workspace and layout capture/restore/settings; verify current desktop behavior only where open. |
| `windows` | G01/G05 · P1.06 · 3 | Checked ordinary Switch and Close and paired Action Sheet Activate, Execute, Close Cancel and Confirm, Pin, Recompute, Replace and Unpin | **R** — Keep checked Switch/Close and action sheet, exact window identity. |
| `virtual_desktop` | G01/G24 · P3.10 · 1 → 2 | — | **D** — Expose stock primary desktop query/switch/move as actually supported; verify safe foreground/native identity. |
| `layout` | G24 · P3.10 · 2 → 2 | Checked saved Layout Preview Search | **R** — Keep real saved-layout Preview and checked receipt/output; inspect primary apply route if baseline provides it. |

### A02.2 — File search/utilities

Shared file and scan owners; retained verified tools. No unsafe writes.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `file_search` | G07 · P1.04 · 3 | Filename, Content, preview and checked file actions | **R** — Retain Filename/Content/preview/file actions and verified settings. |
| `hash_generator` | G04 · P1.09 · 3 → 3 | Text, File, Clipboard, Compare, hosts and controls | **R** — Retain Text/File/Clipboard/Compare and existing independent hosts. |
| `folder_size` | G10 · P2.01 · 2 → 2–3 | Shared scan, table, treemap, prefill and checked effects | **R** — Retain Scan/Cancel, table/treemap/drill; isolated Copy proof only if ordinary primary requires. |
| `file_lock` | G10 · P2.02 · 2 → 2–3 | Shared inspection, host, prefill and checked report actions | **R** — Retain real inspect and report; own process fixture only; avoid arbitrary process actions. |
| `duplicate_finder` | G10 · P2.03 · 2 → 2–3 | Docked roots, real scan, Cancel and verified report | **R** — Retain real root scan, Cancel and report; guarded host/actions only if ordinary stock primary needs it. |
| `zip_extractor` | G10 · P2.04 · 2 → 2–3 | Retained checked Extract and Create, exact Windows writes, attached and existing-popup Triage handoff | **R** — Keep checked Create/Extract and Triage handoff; validate archive path/overwrite authority for new changes. |

### A02.3 — Structured editors

Retain real editors; clipboard boundary serialized; target outstanding primary-only gap.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `json_utility` | G14 · P1.10 · 2 → 3 | Real Text and Tree workflows in a movable, resizable attached frame and retained native rehost. Native Text fills default and compact viewports. | **R** — Keep Text/Tree Format/Minify, retained editor and host; clipboard/IME unresolved verification handled proportionately. |
| `xml_toolkit` | G14 · P1.11 · 2 → 3 | Real Source, XPath, Format, checked file actions and retained floating and native hosts | **R** — Keep Source/XPath/Format, checked imports/outputs and hosts; no retread. |
| `regex_tester` | G14 · P1.12 · 2 → 3 | Live matcher, retained floating and native editors, exact Match and History, stock information selector | **R** — Retain real matching, diagnostics, history, stock information, basic test/substitute route. |

### A02.4 — Stock result routes

Retain existing shared routes; Calculation Pad cross-cutting work only if missing.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `web_search` | G05 · P0.15 · 3 → 3 | Exact Google and general checked web route | **R** — Retain Google/general checked web route; remaining aliases B unless primary. |
| `runescape_search` | G05 · P0.15 · 3 | Checked stock web route | **R** — Preserve stock web handoff. |
| `youtube` | G05 · P0.15 · 3 | Checked stock web route | **R** — Preserve stock web handoff. |
| `reddit` | G05 · P0.15 · 3 | Checked stock web route | **R** — Preserve stock web handoff. |
| `wikipedia` | G05 · P0.15 · 3 → 3 | Checked stock web route | **R** — Preserve stock web handoff. |
| `weather` | G05 · P0.15 · 3 | Checked stock web route | **R** — Preserve stock web handoff. |
| `favorites` | G05/G06 · P1.05 · 3 | Checked canonical CRUD and Search, attached workspace and saved-pin startup. Exact saved local documents, folders and literal HTTP links have paired Windows evidence from list and filtered Search. HTTPS passed focused admission tests. | **R** — Retain canonical CRUD/Search/pin and exact target open. |
| `calculator` | G05/G15 · P1.16 · 3 → 3 | Stock scalar calculation, checked history and Save on Enter Settings | **R** — Retain stock scalar calculation/history; separate Calculation Pad P0.11 below. |
| `unit_convert` | G05/G16 · P1.16 · 3 → 3 | Stock inline unit conversions | **R** — Retain inline stock conversions; advanced panel separate. |
| `base_convert` | G05/G16 · P1.16 · 3 → 3 | Stock inline base conversions | **R** — Retain inline stock conversion result/errors. |

### A03.1 — File mutation

Complete checked primary effects; same plan/proof/undo and recovery; shared write owner.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `batch_rename` | G09 · P2.06 · 2 → 2–3 | Exact opener, attached explicit-root scan, selection and seven ordered typed rule previews | **D** — From real preview to checked Apply, exact selected targets and safe Undo/Recovery; prove stale/refused cases before commit. |
| `search_replace` | G09 · P2.07 · 2 → 2–3 | Exact opener, attached explicit literal search, separate match inspection and approval, read-only preview | **D** — From real preview to checked approval/Apply and safe recovery; retain exact occurrence authority; regex if common baseline primary. |

### A03.2 — File workbench

Complete significant primary native/handoff operation; no unguarded writes.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `diff` | G08 · P2.05 · 2 → 2–3 | Attached Text, Binary, read-only Folder, file drilldown, Folder rules/rescan and automatic refresh | **D** — Keep Text/Binary/Folder read-only, drilldown/rescan; expose significant ordinary primary action gaps without bypassing file safety. |
| `explorer_tabs` | G11 · P2.08 · 2 → 2–3 | Exact passive manager, retained ordered-list draft and checked authoring | **D** — Keep saved list CRUD; checked stock Run on owned Explorer, tab ownership and error handling. |

### A03.3 — Transfers/triage

Primary safe queue/start or checked action; use disposable roots.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `file_operations` | G11 · P2.10 · 2 → 2–3 | Exact attached opener and File Search handoff, read-only Duplicate review | **D** — Expose ordinary stock transfer modes, guarded Queue/Start, receipts, cancellation and recovery; no speculative operation engine. |
| `downloads_triage` | G11 · P2.09 · 2 → 2–3 | Read-only owned rows, checked File Inspect to Hash, Directory Inspect to Folder Size, and ZIP handoff | **D** — Keep Inspect/ZIP handoff; expose ordinary eligible triage actions using canonical proof/review. |
| `recycle` | G11 · P2.17 · 2 → 3 | Exact Search, checked confirmation, one-shot Shell claim and terminal settlement | **V** — Retain checked one-shot confirmation/settlement; isolated cleanup proof only, no real user Recycle Bin. |

### A03.4 — Organizers

Unfinished primary authoring and actions; retain working routes.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `calendar` | G23 · P2.12 · 2 → 2–3 | Retained Day and Week agendas, checked occurrence Details and date re-anchoring, Calendar Search and Upcoming results and date Jump | **D** — Keep day/week/details/search; add normal event create/edit/delete recurrence-safe and Month if primary; exact persisted date. |
| `todo` | G23 · P2.13 · 2 → 2–3 | Standalone Add, numeric priority, Persist Tags, filtering and checked data compatibility. View Todos filter/sort, completion, edit and Note-origin transfer also have evidence. | **D** — Keep Add/filter/completion/edit/note transfer; finish ordinary Search Add and row controls if needed. |
| `activity` | G23 · P2.17 · 2 → 2–3 | Real shared activity items and Hash control | **D** — Keep shared activity; bind stock ordinary details/cancel/retry actions with actual capability. |
| `notification_inbox` | G23 · P2.17 · 2 → 3 | Retained attached Inbox, local facts, read filter, search, paging and checked read changes | **R** — Retain read list/filter/search/read status and canonical worker; alert actions B if secondary. |
| `stopwatch` | G23 · P2.17 · 3 → 3 | Stock Search Start, Show, Pause, Resume and Stop, exact watch selection and checked restart refusal | **R** — Retain Start/Show/Pause/Resume/Stop and exact watch selection. |
| `link` | G05 · P2.17 · 2 → 3 | Stock usage, broken-link result and checked exact local Note opening | **R** — Retain exact stock link search/open, broken result; Todo link if ordinary primary absent. |

### A04.1 — Macro and paste

Current macros/recorder/paste engines; safe primary execute, target focus and Stop.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `macros` | G19 · P1.08 · 3 | Exact attached opener, canonical CRUD, passive picker, retained pins, named stock Search and checked final saved Folder, document, application and App directory | **R** — Keep canonical CRUD, named search and checked final target; arbitrary query modes B unless primary. |
| `mkmacro` | G19 · P1.08 · 2 → 3 | Exact Search, checked drafts and folders, common step fields, retained hosts, scoped ordinary action authoring, flat Step Clipboard, Step Search Replace, single-block Repeat authoring and editing, Delay Run/Stop, live capture, retained Review editor Dock and Pop Out, exact recorded wheel and button edits, Marker and Annotate, and Record Options | **V** — Reuse real typed editor/record/review/Run/Stop; verify simple owned keyboard playback and record shortcut. No full recorder re-test if prior proof applies. |
| `paste_sequence` | G21 · P1.07 · 2 → 3 | Checked authoring, source pickers, mixed Ready, explicit playback in three modes, editor Run and Run Once, named saved Search prompts and scoped Playback Settings | **V** — Keep authoring and 3 playback paths; prove actual owned target playback/suspension if missing. |

### A04.2 — Hot Folder

Canonical rule store, safe Test and enable/disable using owned watcher root.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `hotfolder` | G21 · P2.11 · 2 → 2–3 | Attached disabled Rename draft, owned directory selection, explicit canonical Save and stock cold readback | **D** — Expose stock primary rule draft fields, Test, enable/disable, watcher processing/cancel and history with owned fixture. |

### A04.3 — System/process

Bind real inventory/actions; checked OS authority.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `system` | G24 · P3.10 · 1 → 2 | — | **D** — Bind stock typed system commands and confirmations; non-destructive first, real risky action only in authorized isolation. |
| `processes` | G24 · P3.10 · 1 → 2 | — | **D** — Real inventory/current identity, checked ordinary stock action; refuse stale and unknown targets. |
| `task_manager` | G24 · P3.10 · 1 → 2 | — | **D** — Expose stock real task view/refresh/selection and supported guarded actions, own test process. |
| `sysinfo` | G24 · P3.10 · 2 → 2 | Exact aggregate Search and typed CPU List | **R** — Retain real aggregate and CPU List; ensure actual ordinary sample values, not placeholder. |

### A04.4 — Command tools

Bind checked actions to stock services; isolate effects.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `shell` | G24 · P3.10 · 1 → 2 | — | **D** — Expose stock configured shell editor/query and checked execution (owned benign command), output/error, cancellation if supported. |
| `media` | G24 · P3.10 · 1 → 2 | — | **D** — Expose stock supported media commands with checked canonical service and proper unavailable errors. |
| `ip` | G24 · P3.10 · 1 → 2 | — | **D** — Stock real IP query/result and checked Copy/action; no new networking subsystem. |
| `network` | G24 · P3.10 · 2 → 2 | Exact passive local `net` Search | **R** — Keep local query/rates/units and actual worker; finish primary output only if source shows absent. |

### A05.1 — Input and endpoints

Ordinary gestures/input only; no radial. Serialize physical/native slot and effects.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `keys` | G21 · P3.10 · 1 → 2 | — | **D** — Expose stock typed key intents on owned foreground fixture; preserve authority and stop behavior. |
| `mouse` | G21 · P3.10 · 1 → 2 | — | **D** — Expose stock typed ordinary pointer actions on owned fixture; radial-specific effects excluded. |
| `mouse_gestures` | G21 · P0.18 · 2 → 3 | Checked Four-direction Set Query and local application Execute authoring, individual gesture enablement, release and reveal, Enabled and Practice | **V** — Keep normal gesture authoring/enable/execute; real physical replay blocker tracked; no radial integrations. |
| `volume` | G24 · P3.10 · 2 → 2 | Exact stock attached master Search | **V** — Keep read/draft/checked Set; owned endpoint proof before acceptance, restore baseline. |
| `brightness` | G24 · P3.10 · 2 → 2 | Exact stock attached Search | **V** — Keep per-monitor read/draft/Set; controlled supported monitor test/restore; no unsupported simulated pass. |

### A05.2 — Conversions

Real primary stock results, safe password Copy, no secret receipts.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `timestamp` | G16 · P3.06 · 1 → 2 | — | **D** — Expose stock timestamp conversion workspace/actions and input errors using scalar engine. |
| `date_arithmetic` | G05/G16 · P3.06 · 3 → 2 | Stock inline date results at Stage 3 | **R** — Keep inline and Between; other modes B unless actual primary missing. |
| `random` | G16 · P3.07 · 2 → 2 | Exact standalone Password Generator | **D** — Keep concealed generation; expose common stock policy/edit/Copy safely; no secret logging. |
| `convert_panel` | G16 · P3.05 · 2 → 2 | Both exact Search prefixes | **D** — Keep real physical/base results and Swap; finish ordinary preferences/Copy via canonical engine if absent. |
| `dropcalc` | G16 · P3.05 · 2 → 2 | Exact stock completion and probability result | **D** — Keep exact passive probability result; bind stock explicit checked numeric Copy if common; no calculator history. |

### A05.3 — Tables and diagram

Stock parse/edit/output; shared table/session serialized; separate diagram ownership may fill slot.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `table_utility` | G16 · P3.01 · 2 | Attached typed Table parse, diagnostics, filter, sort and selection | **D** — Retain parse/filter/sort/selection; expose stock ordinary file/clipboard I/O and safe edits if missing. |
| `csv` | G16 · P3.02 · 2 | Attached strict CSV parse, editing, filter, sort and selection | **D** — Retain strict parse/edit/filter/sort; normal file/clipboard transfers, checked output. |
| `diagram_studio` | G17 · P3.03 · 2 → 2 | Exact standalone Search | **D** — Keep Mermaid source/Split/last-good; expose normal save/open and essential baseline visual editing/view route where primary. |

### A05.4 — Small output providers

Retain shared transforms/generation; isolate clipboard/native publication.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `text_case` | G13 · P2.17 · 2 → 3 | Stock transformations, completion and checked literal Copy | **R** — Retain stock transform/Copy; native clipboard proof only if not applicable from prior. |
| `asciiart` | G16 · P2.17 · 2 → 3 | Stock text to multiline art, completion and checked literal Copy | **R** — Retain real output/Copy, no repeated wrap checks. |
| `emoji` | G16 · P2.17 · 2 → 3 | Stock Emoji Search, completion and checked explicit Copy | **R** — Retain stock search/Copy and actual glyph content. |
| `lorem` | G16 · P2.17 · 2 → 3 | Stock word, sentence and paragraph Search, bounded generation and checked literal Copy | **R** — Retain bounded real generation/Copy; no new generator. |
| `qr` | G18 · P2.17 · 2 → 3 | Exact QR Search, attached preview, correction and checked PNG | **R** — Retain preview, correction and checked PNG Save; copy as needed in B. |

### A06.1 — Capture and crop

Shared selector/capture owner; one native controller; positive capture workflow.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `screenshot` | G18 · P1.13 · 2 → 3 | Window, Desktop and Region capture routing, markup, shared output and history, settings and countdown cancellation | **V** — Keep routing/markup/history; demonstrate positive native owned capture and output, cancellation and restoration if pending. |
| `crop` | G18 · P1.14 · 2 → 3 | File picker, Screenshot and Clip, attached Crop, selection, Save As and overwrite, retained fit and Reset | **V** — Keep file/clip/capture selection and checked Save; missing native positive rectangle flow only. |
| `color_picker` | G18 · P1.15 · 2 → 3 | Configured and typed Search, shared picker and parking, sRGBA Settings, normal popup and native Settings rehost | **V** — Keep stock picker/settings/parking; positive owned acquisition, exact sRGBA/Copy and restore. |
| `ocr` | G22 · P2.14 · 2 → 2–3 | Exact Search and checked parking admission, shared recognition worker, retained editable Results | **V** — Keep checked admission and real recognition Results; positive owned region path and safe cancellation/copy. |

### A06.2 — Overlay tools

Use stock overlay ownership and retained session; cannot run simultaneously with capture native controller.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `screen_draw` | G22 · P2.15 · 1 → 2–3 | Independent idle toolbar, checked Start admission, terminal Close, fixed placement and canonical preferences | **D** — From idle/Start to usable drawing, clear/close and stock primary export; safe hidden-root/overlay cleanup. |
| `pinboard` | G22 · P2.16 · 1 → 2–3 | Attached List and checked static capture, publication and exact Close of populated pins | **D** — From checked static capture to positive region pin, placement, close and stock primary persistence/lifetime. |

### A06.3 — Recorder and comparison

Shared screen recorder lifecycle, stock file comparison. Real positive recording/cancel/discard.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `recording` | G19 · P3.08 · 2 → 2 | Exact stock passive Open/Stop Search | **V** — Keep checked Window GIF setup, Stop/Discard; positive Save/output via owned target and release resources; other formats B. |
| `image_compare` | G18 · P3.09 · 2 → 2 | Exact stock typed Search | **R** — Keep real file A/B and Difference; other input modes B. |

### A06.4 — Browser and retained audits

Checked actual discovery/handoff; use spare capacity for earlier unfinished independent non-P4 audit.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `browser_tabs` | G24 · P2.17 · 2 → 3 | Passive completion, scoped Search, instance Rebuild and confirmed Clear, exact checked Switch | **V** — Retain checked current Search/Switch; isolated native discovery/handoff if pending. |

### A07.1 — P4 deferred

Keep existing route; D tail only.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `clipboard` | G13 · P4.01 · 2 → Deferred · 5 final | Retained history, filters and checked clipboard actions | **F** — Preserve current retained history and checked actions; defer all enhancements until D tail. |

### A07.2 — P4 deferred

Preserve existing source/route; no radial-specific implementation before D tail.

| Provider ID | Goal / priority / recorded stage | Existing route (reference) | A action / proposed disposition |
|---|---|---|---|
| `radial` | G20 · P4.02–10 · 1 → Deferred · 5 final | — | **F** — Preserve stock backend and prior GPUI work; defer runtime/designer and radial-specific mouse/capture integrations to D tail. |

### A07.3 — Closeout

Coordinator assigns an independent non-P4 missing or focused pending package.

### A07.4 — Closeout

Independent focused regression/review for prior ready packages.

## 3. Coverage check and independent cross-cutting P0 lanes

Prepared provider allocation: **91 unique IDs**; 45 retain/delta-check, 30 likely implementation delta, 14 likely native/effect proof, 2 deferred. These are a triage proposal, not completion numbers. At Phase 0 compare the ID set against the current stock registration and GPUI dispatch. Add genuinely new providers to the canonical register and an appropriate lane; don't delete existing IDs. Ensure no provider stuck at membership-only, missing primary implementation, or silently unsupported dynamic route.

The provider registration list is not the total user-facing scope. These P0 and companion gates run alongside the lanes above; plan only residual deltas. Reuse daily-driver evidence and exact owner.

| Priority / scope | Required primary result or carry-forward |
|---|---|
| P0.01 launcher | Top-centered query, keyboard-ready show, blank Dashboard vs typed results, list/grid, fuzzy results, checked action and history; preserve existing. |
| P0.02 applications | Saved/indexed Search/open with args/working dir, add/edit/remove, repair, canonical index. Separate from missing provider. |
| P0.03–04 | Existing folder/bookmark search/open/authoring reuse, no duplicated storage. |
| P0.05 Explorer drag/drop | Existing checked receiver and prefill; actual cross-window Explorer drag remains verification pending, not an implementation restart. |
| P0.06 Omni | Six-category checked results and live category Settings; preserve. |
| P0.07–09 | Clipboard Modify, Snippets, Notes/Markdown primary workflows and existing retained windows. Protected/isolated publication proof as applicable. |
| P0.10 MultiManager | Ordinary window capture/restore and current desktop; retain existing workspace and settings. |
| P0.11 Calculation Pad | Existing shared language/evaluation, variables/functions, diagnostics, retained edit/undo, open/save/clipboard, focus and native host. Audit actual gaps only; advanced charts/dependencies/reference/sensitivity in B. |
| P0.12 keyboard/numpad | Physical keypad both Num Lock states, query ↔ result round trip, PgUp/PgDn, focus and navigation. Do not simulate physical input and mark pass. |
| P0.13 hotkey and virtual desktop | Show/hide current desktop and immediate typing, mixed-DPI hardware F2 scenario. Actual receiver and ownership, no duplicate hooks. |
| P0.14 Settings/authoring | **Early visual priority:** stock Settings page, search, sections and plugin membership, live settings, data/recovery, authoring. Match structure now; avoid already closed membership replays. |
| P0.15–17 | Stock Google/general web, temp files and timers; keep real effects/persistence. |
| P0.18 ordinary gestures | Retain authoring/normal invocation; physical press/move/release still required. Radial-specific bindings out of A. |
| P0.19 Jump | Ensure ordinary keyboard target discovery and activation across common screens, retain working hints/geometry. |
| P1 Dashboard/editor/widgets | Use actual shared widget registry, enable useful widgets and retain show/hide/authoring/state; remaining specialized widgets B. |
| Dynamic plugin settings / commands | Use existing dynamic library contract, real discovery and safe unsupported response when stock itself lacks capability; no GPUI stub presenting as functional. Inventory with GUI crosswalk and original G06/G25. |

Reference blockers: Explorer cross-window drag controller stopped at endpoint; physical numpad with both Num Lock states; hardware F2 mixed DPI; injected gesture events intentionally ignored. Also Settings checkbox focus reporting and earlier transient shutdown handle diagnostic remain open. Source and latest BLOCKERS control. Reproduce only when relevant hardware/controller available; no weakening guards.

## 4. Batch acceptance and tracking

For every integrated A package:
1. Exact route/access, stock equivalent input/result/error and state/operations verified at narrowest source/test boundary; ordinary action works, not passive preview alone where effect is primary.
2. Changed effects/drafts/validation/Cancel/Undo/confirmation/async retirement and native authority tested with disposable fixtures. egui unchanged shared behavior tested when touched. Actual nonzero Nextest selection; one build/native slot; no full suite by default.
3. Visible recognizable layout; use stock settings/utility structure and existing components; no placeholder/hidden egui. Existing correct screenshots not repeated.
4. Update affected PLUGIN_MATURITY_REGISTER primary state, corresponding P0 and GUI rows if relevant, evidence links and exact pending native/secondary gaps. Do not promote maturity without its separate gate or close every Gxx merely because primary works. STATUS compact next action and actual branch verification. Commit/push by policy; unused temp logs cleaned.
5. Begin next ready lane immediately. If A primary implementation is exhausted but some mandatory native checks remain blocked, advance independent B/C work without marking A accepted. Once ordinary nondeferred A passes, prioritize B remaining significant behavior. Deferred P4 stays in D tail. No need to restart all lanes after a resumed session.

