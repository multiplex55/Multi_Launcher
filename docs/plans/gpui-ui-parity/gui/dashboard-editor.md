# Dashboard Editor

## Browser Tabs properties

Typed sparse Browser Tabs properties preserve unrelated settings. Checked editor selection leases prevent stale completions from applying to a later selection. Native and visual acceptance remain pending. [Verification](../VALIDATION_LOG.md#designer-calculator-and-dashboard-browser-tabs)

G23 owns `dashboard-editor`. The `dashboard` query offers Dashboard Settings, which opens the retained layout editor. The owner keeps the same draft across dock, popout and launcher hide.

| Criterion | Source-backed behavior |
| --- | --- |
| DASHBOARD-EDITOR-01 | Preserve dimensions, slot ordering, drag/preview, current selection, widget choice and descriptor settings. Reject stale or invalid rows and colliding placement. Preserve separate per-section presentation memory. |
| DASHBOARD-EDITOR-02 | Save validates and publishes the current authorized draft through the layout store. Failure retains the editable draft. A corrupt source remains protected. Closing without Save leaves runtime configuration intact. Preserve both scoped destructive confirmations. |

Select `dashboard_editor_detached_launcher_route_renders_hidden_and_docks_back`, `dashboard_editor_visible_host_buttons_pop_out_and_dock_the_same_draft`, `failed_coalesced_save_and_close_keeps_editor_open_and_draft_retryable` and `corrupt_document_stays_read_only_when_editor_save_is_attempted`. `G23-EGUI-DASHBOARD-QUICK-TOOLS` verifies the actual editor, selected settings callback and close without save. GPUI offers the retained docked editor through the stock Search route and Settings. Grid changes, slot placement, descriptor Add, reviewed Remove, Swap, Save and discard use the checked canonical draft. Recent Notes Properties and Reset now use the checked layout draft. Other widget-specific forms, unexpected native host loss and remaining Jump targets stay open. [Dashboard Editor checkpoint](../CHECKPOINTS.md#p102-checked-dashboard-layout-editor)

[Windows editor captures](../evidence/visual/dashboard-editor/README.md) show the stock attached layout, GPUI's retained attachment and its native editor. [Checked region placement](../evidence/visual/dashboard-editor/README.md#checked-region-placement) verifies selected-slot rectangle drawing, immediate overlap rejection, retained spans on empty-cell moves, dirty Dock, and exact Save and Discard.

## Toolbar Jump Mode

Stock registers the parent controls in `src/gui/dashboard_editor_dialog.rs` lines 1065–1247. GPUI measures the existing controls in `dashboard_editor/jump.rs` and uses the live numeric inputs in `placement_fields.rs`. With no selected slot and all toolbar actions visible, both hosts use the following order.

| Hints | Controls in order |
| --- | --- |
| A–C | Pop Out or Dock, Rows, Columns |
| D–I | Show preview, Snap to free space on edit, Show swap, Show remove, Auto-place nearest, Compact layout |
| J–P | Add slot, Reload, Save, Expand all, Collapse all, Split horizontally, Split vertically |

Hints transfer focus only. The ordinary checked listeners still own editing, saving and host transfer. The selected slot token, draft revision, grid inputs, host mount and eligible controls must still match the measured state. A child menu or modal owns input ahead of the toolbar. GPUI uses a 26 px minimum checkbox height when Jump is enabled.

[Paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-toolbar-jump-mode) covers the attached and native toolbar. Initial focus and dirty native Alt+F4 differed. The [conditional repair button](#warning-recovery) follows Compact layout when eligible. The slot controls below extend the same frame.

## Slot Jump Mode

The stock slot registrations in `src/gui/dashboard_editor_dialog.rs` start at line 1358. GPUI uses `dashboard_editor/jump/slots.rs` with the editor’s existing mounted frame. Draft order determines traversal. The slot token identifies each control even when two labels match. Removal, reorder, disclosure, visibility, swap source and field replacement invalidate stale targets. The actual label, numeric inputs, header actions and menu triggers receive focus.

With both slots expanded, no selection, Show remove and Show swap enabled, the native replay produced these hints.

| Controls in order | First slot | Second slot |
| --- | --- | --- |
| ID, Remove, Select, Swap, disclosure | Q, R, S, T, U | ZC, ZD, ZE, ZF, ZG |
| Widget type, Row, Column, Row span, Column span, Overflow | V, W, X, Y, ZA, ZB | ZH, ZI, ZJ, ZK, ZL, ZM |

The disclosure appears visually first. Its logical position follows Swap. Selecting another slot adds Swap with selected before Swap when Show swap is enabled. Collapsing a slot removes the second group. [Paired evidence](../VALIDATION_LOG.md#p019-dashboard-editor-slot-jump-mode) verifies separate activation and the selected branch. Selected widget fields and Reset can change the hint sequence. [Weather Properties Jump](#weather-properties-jump) follows the same selection and visibility rules. Stock’s `DashboardEditorDialog::preview` at `src/gui/dashboard_editor_dialog.rs` line 2818 handles pointer selection and drag without registering cell hints. General Preview acceptance remains separate.

## Chooser Jump Mode

Widget type and Overflow share a controlled Kit Popover in `dashboard_editor/slot_fields/chooser.rs`. While the popup owns focus, its visible options replace the editor hints. The opening generation, slot token, trigger, input, host and draft revision must still match. Widget type settles pending fields before opening and refreshes its checked target after each successful keyboard edit. Hint selection only moves focus.

| Menu | Initial hints | Fresh Space | Fresh Return | Pointer selection |
| --- | --- | --- | --- | --- |
| Widget type | A–F in sorted registry order, beginning with `browser_tabs`, `calendar`, `clipboard_recent` and `clipboard_snippets` | Commit and stay open | Commit and stay open | Commit and close |
| Overflow | A scroll, B clip, C auto | Stay open with the previous value | Close with the previous value | Close with the previous value |

The [paired Windows receipt](../VALIDATION_LOG.md#p019-dashboard-editor-chooser-jump-mode) covers attached and native Widget, native Overflow, scrolling, separate Escape stages and the differing stock attached Escape outcome. A separate GPUI replay retained a pending Timers count of 7 across two Widget changes.

## Properties Jump Mode

The selected panel contributes to the same measured frame as the editor toolbar and slots. The deferred property renderers register only mounted controls. Selection, widget type, input identity, mount and revision must remain current. The existing Reset handlers and destructive confirmation policy still own changes.

Stock `render_selected_settings` registers Reset after the slot actions. Timers uses the widget settings counter in `src/dashboard/widgets/active_timers.rs`. When visible, Count and Show recent completions follow Pop Out or Dock and precede Rows. Missing or malformed Timers fields leave the available Reset button eligible.

GPUI binds Reset for Recent Notes, Quick Tools, Todo, Recent Commands, Frequent Commands, Timers, Clipboard and Snippets, and Pinned Commands. The two command-count widgets share a renderer. [Paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-properties-jump-mode) verified Timers Count, Show recent completions, Reset focus and separate confirmation. GPUI also verified Pinned Commands Reset after switching selection. Other Reset routes still need physical verification. Additional property targets remain open.

## Warning recovery

Stock `dashboard_editor_dialog.rs` lines 1144–1172 collects normalized layout warnings, blocked layout actions and disclosure persistence warnings. GPUI reads `DashboardDraft::normalization_warnings` from the checked draft and merges, sorts and deduplicates those sources in `dashboard_editor/layout_warnings.rs`. The amber warnings stay visible with Preview unchecked. Red placement conflicts separately govern Save. Generic status messages and stale draft errors do not offer repair.

With a live selection and at least one warning, Auto-place nearest free slot appears after Compact layout and before Add in Jump order. The selected slot need not be named in the warning. Both nearest actions use the same checked placement operation. An unchanged successful placement can clear a blocked warning. A full grid can still expose the action and explain why placement failed.

[Paired Windows evidence](../VALIDATION_LOG.md#p019-dashboard-editor-warning-recovery) verified focus-only J and a fresh Space repairing an overlapping Quick Tools slot without writing until Save. Stock materialized default Quick Tools settings when the selected panel was displayed. The [P1.02 receipt](../VALIDATION_LOG.md#p102-dashboard-editor-quick-tools-default-persistence) verifies the GPUI checked draft now stages those defaults only for the selected slot and publishes them through Save.

## Quick Tools default persistence

Stock `QuickToolsWidget::settings_ui` materializes the five typed query rows, Preferred columns 3 and Visible rows 2 when the selected Properties panel is visited. GPUI uses the checked Dashboard draft to stage missing typed members while retaining custom values, legacy query rows and opaque settings. Unvisited slots remain untouched. The automated test covers a raw absent `settings` member; the paired Windows replay kept the neighbor's opaque-only settings object. Rendering does not write the Dashboard file; explicit checked Save is required. Invalid settings stay on the checked Reset path.

When field creation is blocked by host verification, focus or a dialog, GPUI retains the fields and applies the checked materialization once authorization returns. The deferred flag travels with the input state through Pop Out and Dock. The same-host deferred attempt leaves pending text and the current Jump identity intact. Independent source review covered the admission path. The [P1.02 receipt](../VALIDATION_LOG.md#p102-dashboard-editor-quick-tools-default-persistence) records the pre-fix GPUI result, 61/61 focused tests and matching paired saves.

## Reset review Jump Mode

Each opening of the widget Reset review owns its measured Confirm and Cancel buttons. The scoped dispatcher checks the active host and dialog, editor mount, selected slot, draft revision and opening generation. The title X stays accessible through ordinary navigation. The editor receives no hints while the review owns focus.

A focuses Confirm and B focuses Cancel. Fresh activation follows the existing checked review callbacks. The capture handler respects keys already consumed by Jump. [Paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-reset-review-jump-mode) verified cancellation and a Timers reset without changing the sibling slot. In both hosts the first Escape removes the hints. A second Escape closes only the GPUI review and leaves the stock review open.

## Remove review Jump Mode

The review uses the settled slot ID or, when absent, the widget name in `Remove slot '{label}'?`. It asks `Remove this slot from the dashboard?` without the Reset warning. Reset and Remove share focus and key handling, with a separate operation, opening generation and target slot for each review. Removing an unselected slot is allowed. The checked callback requires the same selection, mount, host, revision, token and reviewed slot configuration.

A focuses Remove and B focuses Cancel. The title X cancels without a hint. The [paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-remove-review-jump-mode) verified that a fresh Return removed only Timers when two slots had the same ID. The sibling remained in place. As in Reset, the first Escape clears hints and only GPUI dismisses the review on the second Escape. Review placement and the stock instruction banner still differ.

## Quick Tools Properties Jump Mode

The selected Quick Tools panel contributes Preferred columns, Visible rows, then Query, Auto submit, enabled move arrows and Remove for each row, followed by Add tool. The editor and widget counters advance separately in stock. GPUI resolves equal positions using the stock length-prefixed semantic paths. Disabled arrows still advance the widget counter. Only measured, eligible controls receive hints.

The active slot, field generation, control epoch, ordered row IDs and input entities identify the current panel. Duplicate query text is allowed. Each row keeps its identity across moves. A hint focuses the existing input or button. Fresh input goes through the checked property listeners, including pending edits and composition guards. A successful removal or move to the list edge returns focus to the editor if the focused action disappears or becomes disabled.

The [paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-quick-tools-properties-jump-mode) verified the exact native hint sequence, retained query editing across Pop Out, layout and row changes, and keyboard reentry after removal and both edge moves. That replay did not exercise Save. The separate [Quick Tools defaults persistence](#quick-tools-default-persistence) replay verified selected-only Save.

## Count and toggle Jump Mode

Recent Commands and Frequent Commands use a shared count renderer with a separate widget identity for each. Clipboard and Snippets uses the two retained inputs in Clipboard items and Snippets order. Jump measures the numeric control separately from its caption. The selected slot, widget, mount, input entities and revision must still match. Numeric dragging and active text composition block Jump. Invalid settings leave Reset available.

The [paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-count-and-toggle-jump-mode) verified independent command counts and a pending Snippets edit retained across Pop Out. Show system snapshot received D in the scrolled attached panel and F with both grid fields visible. Selecting its hint only focused the checkbox. Fresh Space changed the setting through the existing checked listener. One immediate shortcut after programmatic GPUI selection required pointer refocus.

## Pinned Commands parent Jump Mode

Each retained row contributes Choice and Remove in order. Add action and Layout follow the rows. A duplicate or unresolved action ID keeps its own row token. The mounted frame checks the selected slot, selection epoch, ordered row tokens and current catalog revision. Choice and Add action require an available catalog. The existing menu triggers and checked edit callbacks handle fresh activation. Removing a focused row returns focus to the editor so Shift+Space can reopen Jump immediately.

The [paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-pinned-commands-parent-jump-mode) verified changing only the first duplicate to Jade, preserving the change through Pop Out, removing the second duplicate and appending Cedar. Both editors switched from List to Grid through the existing chooser without executing a pinned command.

## Pinned Query Results parent Jump Mode

The selected panel registers Engine, Query, Suggestions, Limit, Refresh every, Mode, Minimum when Throttled, Click and Reset in stock order among the toolbar controls. A hint focuses the control. Fresh activation opens the existing checked chooser or Reset review. An open child suppresses parent hints. The parent tracks the current trigger generation so an unmounted or stale popup cannot retain or release another opening's suppression.

The [paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-pinned-query-results-parent-jump) matched the native control sequence and verified focus before opening each menu. Manual hid Minimum, and restoring Throttled revealed it. Attached query text survived Pop Out. The attached viewport produced different hint ranges and Reset letters. Stock did not show the GPUI numeric focus ring and its attempted keyboard edit had no visible effect. The [child chooser replay](../VALIDATION_LOG.md#p019-dashboard-editor-pinned-query-results-child-chooser-jump) covers menu hints. Native disappearance of an eligible trigger remains open.

## Pinned Query Results child chooser Jump

Engine, Suggestions, Mode and Click menus own the Jump frame while open. A hint focuses a current option. Fresh Return or Space applies the checked choice and leaves the menu open. Pointer selection closes the menu. Suggestions replace Query in the retained input. A stale or removed option cannot apply to a later opening.

The [paired replay](../VALIDATION_LOG.md#p019-dashboard-editor-pinned-query-results-child-chooser-jump) verified native choices, two-stage Escape and attached Mode selection. GPUI also retired a focused suggestion after watched actions changed and reopened only current rows. Stock's pointer-opened Suggestions did not consistently establish Jump scope during calibration. Menu placement, tint and accessibility presentation differ. The stock attached Escape closed the editor in the tested route.

## Pinned Commands chooser Jump Mode

The Dashboard Editor gives each open Action or Layout list its own Jump session. The list shares measured rows and viewport clipping with the Widget and Overflow choosers. Action keeps the projected catalog order, selected slot, row token and expected key. Layout has two choices, Grid and List, and remains independent of catalog changes. Hints move focus without editing. Fresh Return or Space applies the checked setting and keeps the chooser open. Pointer selection applies it and closes the chooser. No pinned command runs.

The [paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-pinned-commands-chooser-jump-mode) verified that replacing a focused favorite clears item focus while retaining the unresolved setting. Return remained inert until the new item received focus. The initial GPUI replay missed an external `actions.json` replacement. The [Saved Actions watch replay](../VALIDATION_LOG.md#p002-saved-actions-watch) then verified that the attached popup stays open, drops Jade and shows Onyx in both frontends. Fresh Return left the unresolved row intact until the user chose a current item. The attached stock Action Escape sequence also closed the editor in one replay.

## Todo Properties parent Jump Mode

The Todo panel registers Count, Show progress bar, Status, Minimum priority, Sort, Query override and the Suggestions trigger when choices are available. The input handles follow their existing transfer order of Query, Count and Minimum priority. Jump uses the stock visual order and the current selection, mount and field identities. A number drag or active text composition blocks hint admission. Invalid settings retain Reset.

The [paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-todo-properties-parent-jump-mode) verified typing into the numeric inputs, focusing Show progress bar before toggling it, and opening each menu with a separate Return. The edited query survived Dock and Pop Out in both modes. GPUI also retained native query focus after transfer. The corrected Progress and menu badges overlay each control’s right edge. Stock places them outside. The original generic Suggestions menu displayed more rows in GPUI.

## Todo chooser Jump Mode

Status, Sort and Query suggestions use the shared Dashboard list measurement and their own opening, focus and scroll state. Opening settles the current Query override before capturing the draft revision. Selection requires the same slot, mount, query input, ordered options and foreground host. A hint moves focus. A fresh Space or Return applies the checked setting and keeps the chooser open. A pointer choice applies it and closes the chooser. Query suggestions update the retained input without dispatching a command.

The [first Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-todo-chooser-jump-mode) exposed a native Suggestions popup that overlapped its trigger. The corrected paired replay verified Suggestions above the trigger in the native editor and below it when attached. The same wheel step exposed different rows. In the scrolled attached replay, two Escapes also closed the stock editor. GPUI dismissed only the chooser and retained the query through Pop Out.

## Recent Notes parent Jump Mode

Recent Notes uses one editable Count field with whole-number dragging and a checked range of 1–50. Enter or blur settles the number. Malformed text restores the saved value. The transfer receipt carries both Tag and Count, including the focused field, and checks the mounted input identities before moving them. Active composition blocks the transfer. Invalid settings retain Reset. The Tag field shrinks to fit and caps its width at 280 px. Show snippet displays a checkmark when enabled.

Direct Save after a transfer exposed a focus loss when the editor became busy. Save now moves editor-owned focus onto the mounted Save button before monitoring it for blur. The [verification log](../VALIDATION_LOG.md#p019-dashboard-editor-recent-notes-parent-jump-mode) records both earlier no-write failures and the focused reruns.

Jump measures Count, Filter by tag, Show snippet and the existing Open Mode trigger. In the [paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-recent-notes-parent-jump-mode), both native editors assigned B/C/F/H and both scrolled attached editors assigned B/C/D/E. Snippet changed only on fresh Space. Return opened the three modes and Escape retained Dialog.

Dock clamped a pending 59 to 50. GPUI restored Count focus after Dock and Tag focus after Pop Out. Stock preserved the values without an equivalent visible Tag focus ring on Pop Out. Direct GPUI Save from restored Tag focus succeeded. Both saved layouts decoded to the expected three changes and retained the Timers sibling and opaque witness.

## Recent Notes Open Mode Jump

The Open Mode trigger and its popup have separate focus handles on each mount. Opening the chooser settles Tag and Count against the captured inputs and binds the resulting draft revision. Active composition, a replaced input or an unrelated revision prevents adoption. A child hint focuses a measured option. Fresh Return or Space updates only the selected slot’s Open Mode and keeps the chooser open. Pointer selection applies and closes. No note opens and no query runs through this settings path.

The [paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-recent-notes-open-mode-jump) verified the pending Count clamp and retained Tag when opening the list, focus before activation, keyboard and pointer selection, and transfer without the popup. In both native editors the first Escape cleared active hints and the second closed the list. With no hints active in the attached list, Escape closed the stock editor and lost the unsaved edits. GPUI closed only the list. The stock transfer replay repeated the edits and clicked outside the list before Pop Out. GPUI’s list and trigger are wider in both hosts.

## Weather Properties

The selected `weather_site` slot exposes Location, Dashboard default with Use default when a preference is present, and URL template. The editor reads the startup Dashboard settings. GPUI has no live writer for the default location. A missing default omits the entire default row. An explicitly empty default still shows Use default.

A missing URL takes the literal Google weather query for the first available location. Later Location edits and Use default preserve an existing URL. Nonblank edits retain their original text. Clearing a field permits defaults to fill it again. The checked draft preserves unrelated object members. A wrong field type reports a parse problem and projects typed defaults. Non-object settings require reviewed Reset, which replaces the slot settings.

Both retained inputs participate in composition, pending edits, transfer and review checks. The [paired Windows replay](../VALIDATION_LOG.md#p102-dashboard-editor-weather-properties) verified that Use default restored `Fixture City` while retaining a custom URL. An edit made after Dock survived Pop Out and both saved layouts matched after decoding. GPUI retained URL focus after Dock. The stock replay clicked the field before typing.

Without a default, both editors inferred the URL from the first typed character and retained it as Location grew. After clearing the URL, stock repopulated it immediately and GPUI repopulated it on blur. Non-object settings still require explicit GPUI Reset. Visual and focus equivalence and runtime tile activation remain open.

## Weather Properties Jump

The selected panel registers Location, Use default when the Dashboard preference is present, and URL template. An explicitly empty preference keeps Use default. With no preference, URL template follows Location directly. Reset follows the visible slots and remains available for invalid settings. The measured hints use the retained inputs, the mounted button and the same checked handlers as ordinary editing. A hint moves focus. Activating Use default takes a fresh key and preserves the custom URL.

The [paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-weather-properties-jump) matched B Location, C Use default and F URL template with a configured or explicitly empty default. With a missing default, C reached URL template. In the configured pair C preserved both edits until a fresh Return restored only Location. Dock and Pop Out retained the edited URL. The narrower stock attached editor showed a different set of controls, so Reset received Z in stock and ZD in GPUI. The Weather controls matched B/C/D in both attached editors.

## Tempfiles Properties

The selected Tempfiles panel edits Show up to (1–50 files), Refresh every (1–300 seconds) and Refresh mode. Throttled exposes Minimum interval (1–300 seconds). The editor accepts fractional seconds. Numeric edits belong to the retained checked draft and settle before the mode hides a field or the editor changes hosts. The selector follows the stock legacy manual flag. From Manual, choosing Auto directly keeps Manual selected. Choosing Throttled first clears that flag, allowing Auto.

The [paired Windows replay](../VALIDATION_LOG.md#p102-dashboard-editor-tempfiles-properties) verified 1 file and 12.5 seconds with a pending 7.5-second minimum. Dock and Pop Out preserved the values. GPUI restored focus on the minimum field, while no equivalent ring appeared in stock. Both saves changed only the selected slot’s five typed settings. The opaque witness and Timers sibling remained intact. Jump targets for this panel and its chooser are separate work.

## Tempfiles Properties and mode chooser Jump

File limit and Refresh every use the retained numeric inputs. Refresh mode uses the mounted trigger. Minimum interval participates only when Throttled is effective. Measured visible controls interleave with the editor toolbar and slots. The existing Reset review remains separate.

The three-option popup shares keyboard and geometry handling with Recent Notes. Each opening retains the exact selected slot and the widget’s own inputs, two for Recent Notes or three for Tempfiles. Pending numeric edits settle before opening. The [paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-tempfiles-jump) verified that B focused Manual without changing Throttled, then a fresh Return changed the mode and hid the minimum field while the chooser remained open. Both editors omitted the minimum hint in Auto, retained Manual on a direct Auto attempt and restored the edited 8.5-second minimum after returning to Throttled. The GPUI Recent Notes regression replay applied Fill query only in the native editor and Open note panel in the attached editor. Popup width, badge styling and banner differences remain.

## Parent Jump status

The parent uses the upper-right corner of its owning viewport. For an attached editor this is the launcher viewport. For a popped-out editor it is the native editor viewport. A valid prefix narrows the hints. Invalid input preserves the accepted prefix and gives recovery instructions. Backspace restores the previous prefix or the initial prompt. Selecting a hint transfers focus and clears the parent status without activating the control.

The [paired Windows replay](../VALIDATION_LOG.md#p019-dashboard-editor-parent-jump-status) verified viewport placement, Escape, sibling Settings focus, Z followed by invalid Z, Backspace recovery and A focusing Dock before a fresh Enter. Dock did not carry the status into the attached host. GPUI retained its existing badge tint and placement. Stock used blue prefix badges. Focused tests covered the empty and unavailable outcomes. GPUI leaves ordinary typing uncaptured for a measured empty frame.

## Child Jump status

Each Dashboard chooser and slot review owns an independent hint session and status. A child suppresses the parent banner. The painter checks the exact opening and current frame before drawing in the owning viewport. Invalid feedback can change with an unchanged prefix. Backspace restores the prompt. A completed hint focuses the existing option or review button and clears the feedback before a separate activation. The first Escape clears active hints and the next follows the existing chooser or review dismissal policy.

The [paired child status replay](../VALIDATION_LOG.md#p019-dashboard-editor-child-jump-status) verified Widget invalid-hint recovery, Remove and Reset review ownership, and Pinned Layout and Tempfiles mode edits. Both latter popups remained open with feedback cleared after fresh activation. The second Escape closed the GPUI Remove review while the stock review stayed open. Both Dashboard files remained unchanged. Other child routes, scroll behavior and exact badge and popup dimensions remain open.

## Query List parent Jump

The [Query List parent Jump receipt](../VALIDATION_LOG.md#p019-dashboard-editor-query-list-parent-jump) passed 83/83 grouped focused tests. Retained inputs and the closed Refresh mode trigger participate in measured order. Conditional Minimum, Show descriptions and Reset follow the selected panel state. The parent suppresses hints on the Kit list focus transition. Paired native replay verified control order, checked Query edits and retained draft through Dock. [Windows replay](../VALIDATION_LOG.md#p019-query-list-properties-jump-windows-replay)

## Query List Refresh mode child Jump

The [child Jump receipt](../VALIDATION_LOG.md#p019-dashboard-editor-query-list-refresh-mode-child-jump) passed 85/85 focused tests. The checked shared mode chooser uses separate Query List targets and exact input, mount and popup receipts. Fresh keyboard activation keeps the menu open. Pointer selection closes it. Escape clears hints before returning to the trigger. Paired native replay verified Manual activation and menu dismissal. Attached GPUI replay also verified two-stage Escape and pointer selection. Stock attached chooser and visual acceptance remain open. The [paired Folder runtime replay](../VALIDATION_LOG.md#p019-query-list-runtime-jump-windows-replay) is recorded separately. [Windows replay](../VALIDATION_LOG.md#p019-query-list-properties-jump-windows-replay)

## Scratchpad Properties checkpoint

Scratchpad Properties expose the typed storage file, refresh mode, refresh interval, conditional throttle interval, save debounce and reviewed Reset. Exact slot, mount and draft revision protect edits, including active text composition. Focused verification passed. Native, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#network-membership-and-scratchpad)
