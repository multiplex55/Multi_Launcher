# Dashboard Editor visual baseline

GUI ID: `dashboard-editor`. Captured November 29, 2026 on Windows. Both frontends used the same disposable default 3 × 3 layout, dark theme and 1516 × 937 physical-pixel launcher on the same display. The scaling percentage was not independently measured. The executable SHA-256 was `03463E150751F1D1A8C1AB5C0B430FD25C46C89C1F473F07FB0D24CFE18C9C8F`, built from the source changes committed in `2ef400fcb`.

- [egui attached editor](egui/default-attached.jpg) opened through Settings → Edit Settings → Search settings `dashboard` → Customize dashboard search result → Customize Dashboard. The attached frame measures approximately 509 × 420 in the launcher capture. Settings stays open alongside it.
- [GPUI current editor](gpui/default-attached.jpg) opened through the launcher home Customize Dashboard button. The inline editor consumes the lower part of the launcher, approximately 1486 × 532, and compresses the dashboard above it. The disposable profile had no dashboard file, so the visible warning accompanies the last-good default layout.

The stock editor groups dimensions, Preview options, and Add slot, Reload and Save into compact controls above collapsible slot rows. GPUI uses full-width slot and widget buttons and puts Reload and Save below both lists. Bring the ordinary controls and slot editing into a compact retained editor while preserving checked draft operations. The stock Pop Out created a distinct native editor window in this run. Its capture returned underlying launcher pixels, so this record includes the attached comparison only.

## Attached GPUI replay

The corrected candidate SHA-256 `9A3B4158F61AF9F2797BD5104A3A8EFBEBCBCEB0154D73B0EAA1C4108344AAD9` used the same disposable profile and launcher size. The editor opened from Customize Dashboard as a 510 × 420 attached frame over the dashboard, leaving Search and the Timer tile in place. Smaller controls and a fixed footer fit the default size. The replay changed Rows to four, moved and resized the frame, and discarded the retained draft. The launcher regained Search focus and no dashboard file was written.

- [GPUI attached editor after reconciliation](gpui/default-attached-reconciled.jpg)

The stock Preview and slot-control organization, native Pop Out and Dock, and Settings route comparison remain open.

## Draft preview replay

The corrected Windows candidate SHA-256 `B40776F53C729C810CD1DEFFC43C351128CEE6D411C82853F0ABDF3D6E8CFE8F` ran on the same display and launcher dimensions with Windows accessibility active. Customize Dashboard opened a saved four-row, three-column disposable layout with nine slots. Show preview displayed their positions. Rows + added a fifth row to the preview while the dashboard underneath kept its saved grid. Discard closed the editor and the file still held four rows. Dragging slots directly in the preview remains open.

- [GPUI unsaved grid preview](gpui/unsaved-grid-preview.jpg)

## Native Pop Out and Dock replay

On the final Windows candidate SHA-256 `678532077AC6F208E9D75131E58248F2D51A10D97AB633676B8D781F1DD8C1B1`, Customize Dashboard opened the attached editor in the same disposable profile. The 1516 × 937 launcher had a saved 4 × 3 grid. An unsaved 5 × 3 draft transferred to the native 512 × 452 editor. Enabling preview in the native window and clicking Dock returned the same preview and draft to the launcher, with the native window retired. Discard left 4 × 3 saved after clean shutdown.

- [GPUI native editor with unsaved preview](gpui/dirty-native.jpg)

## Dirty Dock from hidden-launcher Settings

On November 30, 2026 the locked Windows artifact at `86de271e1` (SHA-256 `632F54CE3B74213BF6BA0B9FD2B359C71E8A336BF54383E3DEC95467AB565371`, PID 21684) opened a dark 1516 × 937 launcher with the disposable saved 4 × 3 layout and both Paste Sequence shortcuts unset. The same display scale as the earlier GPUI capture was used. The OS scaling percentage was not independently recorded.

Edit Settings opened the remembered native Settings window (HWND 59441494). Window Search switched to the owned Character Map witness with Hide After Run enabled. The original launcher (HWND 47254802) was absent from the visible window list before Settings Search `dashboard` and twice Enter opened the separate native Dashboard Editor (HWND 85000508). The launcher stayed hidden and Settings remained open. Rows + and Show preview produced the unsaved 5 × 3 draft. Dock returned that draft and preview to the original launcher, retired only the Editor HWND, and left the exact Settings HWND available. The returned launcher was foreground. Discard and reopen restored 4 × 3, and orderly shutdown left the layout file byte-identical.

The [docked screenshot](gpui/hidden-settings-dirty-docked.jpg) shows the retained grid preview and fixed footer in the compact attachment. The [stock attached baseline](egui/default-attached.jpg) used the saved default 3 × 3 grid. It remains the layout reference for the compact control groups. Direct preview dragging and unexpected native host loss remain open.

## Selected-slot preview baseline

On December 1, 2026 the [stock selected preview](egui/selected-preview.jpg) and [GPUI preview before region placement](gpui/selected-preview-before.jpg) used dark 1516 × 937 launchers, the same display and byte-identical disposable four-row, three-column layouts. Both Paste Sequence shortcuts were unset. Active occupied row 0, column 0 and was selected. Tools occupied row 0, column 2. Recent occupied row 2, column 0. Settings was open alongside the editor in both runs. The stock executable SHA-256 was `9931CBAD1438663013A8512019B2103899AA5E5FCCE47457236648324740369E`. The GPUI baseline was the Recent Notes candidate with SHA-256 `936CD51DFC63B507C292509F7C999809EBC143A12006D3B009E179583263FBE4`.

The stock preview uses square cells and places its placement options above the grid. GPUI has a wide compact grid and explicit position and span controls below it. The stock capture verifies its starting layout and selection. One controller drag inside the stock grid did not produce a verified placement change. Stock source allows the selected slot's replacement rectangle to start from any preview cell. It checks occupied cells and applies the new position and span upon release.

## Checked region placement

The locked GPUI candidate over `cea484b27` (SHA-256 `E5EA11B063E869572B6AEB950F5B676CF103294F57EAFA150FDC8BF70D038A3A`) moved Active from (0, 0) to (1, 1) and expanded it from 1 × 1 to 2 × 2 by dragging across empty cells. A second drag crossed the Tools slot and [reported an overlap](gpui/placement-conflict.jpg) while preserving the valid draft. An empty-cell click moved Active to (0, 0) with its 2 × 2 span still present.

Pop Out preserved the selected Active slot and current draft. A reverse drag in the independent 512 × 452 native editor returned Active to (1, 1) with 2 × 2 spans. Dock retired the exact popup and restored that draft in the original launcher. Explicit Discard closed the editor and left the layout file byte-identical.

The corrected locked build (SHA-256 `07E0C1EE63BCC8DDBFC91781C189D5F2A976DEF2C6629A4BF392C9901741AF84`) verified the [accepted rectangle immediately after moving focus through the attached resize grip](gpui/placement-after-resize.jpg). The file still matched its original SHA-256 while the new rectangle was in the draft. Explicit Save wrote (1, 1), 2 × 2 for Active. The grid and the Tools and Recent slot records were identical to the baseline.

Nextest run `e71411b6-7b26-41f6-bd27-d12160d84b74` passed the two selected geometry and stale-selection tests.

## Recent Notes Properties

On December 1, 2026 the [stock Properties reference](egui/recent-notes-properties.jpg) used the dark 1516 × 937 launcher and the same display as the earlier captures. Both Paste Sequence shortcuts were unset. The disposable four-row, three-column layout contained Active, Tools and Recent. Recent showed two notes with snippets and Open note panel selected. The third fixture note was available below the configured count. The launcher's Notes watcher populated the tile after an update to the newest note. The selected stock settings put count, tag, snippet and mode under the slot list. Reset to defaults opened a separate Reset widget settings confirmation.

The first GPUI executable (SHA-256 `AB6EB9695DA2B306A8E2C707BC195B7A50D2DB642829D52A4553BB6F4AA1E581`) completed a no-selection Pop Out and Dock. Selecting Recent Notes terminated the process, with Windows Application Error recording `0xc000041d`. Deferred field initialization and separate form rendering corrected the first-open failure. The [matched final GPUI form](gpui/recent-notes-properties.jpg) uses the same disposable notes, initial count, tag, snippet and mode settings.

The corrected selection build (SHA-256 `F8BBFA6D64870E1F3AADA156FBEAA116B90B392A081D856DA1DC7B5AD07BCF27`) verified attached tag editing, direct native typing at the retained caret, Undo and Redo, and the first key reaching the same tag after Dock. Save wrote count 1, tag `urgent`, Show snippet off and Fill query only. The opaque settings member, both neighboring slots and the Recent slot placement were unchanged. The live tile showed only Fresh Urgent and its tag. Its click filled the literal `note open ` prefix. Canceling Reset preserved the current settings. Confirming Reset restored the defaults in the draft. Discard left the saved layout byte-identical.

The final scroll correction (SHA-256 `636C6BF07086494D90EB87436FBBF63045494782390BBCDB2FA7815781A4CB41`, over `0d54ef6bd`) kept the active tag and lower controls visible when popping out. After Dock, the [same focused tag stayed in view](gpui/recent-notes-properties-docked.jpg) and the next key was inserted at its previous caret. The exact popup retired and Discard verified the original layout hash.

Nextest run `2df33ebc-7ae4-41a8-9097-bc09f14864dc` passed both selected checks for positional slots, opaque settings preservation and explicit Reset of malformed settings.

## Todo Properties stock Windows reference

The stock `930F5A5232EF747FB4E39698B5F1AEAAE90854F910D20A99615DC58F43152636` stable launcher opened Dashboard Editor from launcher Search `dashboard`. The disposable 3 × 3 layout began with SHA-256 `AB8A7C2E45B3C5B832DF14F9776FB915A92A63FDD008ACFBC9D2C7C2F163AECA`. Both Paste Sequences shortcuts were unset. The selected Todo slot and neighboring Timers slot used actual saved configuration.

- The attached form has List controls with inline count and priority, a progress checkbox and compact status and sort menus. Open action contains a 280-pixel Query override and a separate suggestions menu. [Properties](egui/dec10-todo-properties-egui-stock-open-action.jpg) [Status](egui/dec10-todo-properties-egui-stock-status.jpg) [Sort](egui/dec10-todo-properties-egui-stock-sort.jpg) [Suggestions](egui/dec10-todo-properties-egui-stock-suggestions.jpg)
- Cancel left the stock Reset confirmation without changing the draft. Changing count to 1, turning progress off, selecting Open and Alphabetical, setting minimum priority to 2, and entering `todo edit Review work package` left the layout bytes unchanged until Save. Native undocking and Dock retained the edited settings. [Reset](egui/dec10-todo-properties-egui-stock-reset.jpg) [Draft](egui/dec10-todo-properties-egui-stock-draft.jpg) [Native draft](egui/dec10-todo-properties-egui-stock-native.jpg)
- Save published just the edited properties, preserved the opaque Todo settings key and neighboring Timers slot, and showed only Work on the Dashboard. Card-level Open todos filled the configured query and opened the separate stock Todos creation form. [Published card](egui/dec10-todo-properties-egui-stock-published.jpg) [Creation form](egui/dec10-todo-properties-egui-stock-query-override.jpg) [Literal query](egui/dec10-todo-properties-egui-stock-query-text.jpg)

### First GPUI Todo Properties replay

The stable `99AD91A135135356D12C2016E866A73843D8035EEE5AD1E1BD796ADBEA2C2EE2` candidate saved a direct focused count edit from 2 to 1. The Todo slot's opaque key and neighboring Timers slot survived. Return from priority entry allowed a subsequent drag of the same field from 2 to 12. [Stock initial form](egui/dec10-todo-properties-egui-matched-initial.jpg) [GPUI initial form](gpui/dec10-todo-properties-gpui-initial.jpg) [Numeric-only draft](gpui/dec10-todo-properties-gpui-number-only.jpg) [Priority scrub](gpui/dec10-todo-properties-gpui-number-scrub.jpg)

The status menu displayed Open, but clicking the row closed the menu and left All selected. Pop Out removed the attached editor after typing a query override and produced no visible native editor. The launcher stayed responsive. The stock comparison also showed missing visible checkbox and dropdown indicators, 24-pixel GPUI numeric fields versus 28 pixels in stock, and a missing Open action divider. These differences keep the Properties checkpoint open. [Status menu](gpui/dec10-todo-properties-gpui-status.jpg)

### Corrected controls and rehost replay

Stable `DCFB41AE867377A1251BBA06A2C3C7866DCDE4A269EACF8AE011610A0729316A` visibly added the 16-pixel checkbox and checkmark, 28-pixel number and menu controls, dropdown arrows and Open action divider. Clicking Open stuck, keyboard Down and Enter selected Alphabetical, and the suggestions menu showed stock Todo command order. The Alphabetical caption still truncates. [Controls](gpui/dec10-todo-properties-gpui-corrected-initial.jpg) [Status](gpui/dec10-todo-properties-gpui-corrected-status-menu.jpg) [Suggestions](gpui/dec10-todo-properties-gpui-corrected-suggestions.jpg)

Count 1, progress off, Open, minimum priority 2, Alphabetical and a literal override stayed off disk before Save. Pop Out and Dock preserved the focused query and draft. A native `x` appended at the retained caret, then immediately removed with Backspace before Dock, exposed a persistence race. The attached field displayed the shortened query, but the first Save wrote the previous version ending in `x`. Re-entering the literal attached and saving again matched every stock setting, preserved the opaque key and neighboring Timers slot, and showed just Work on the live card. [Draft](gpui/dec10-todo-properties-gpui-corrected-draft.jpg) [Native](gpui/dec10-todo-properties-gpui-corrected-native.jpg) [Caret](gpui/dec10-todo-properties-gpui-corrected-native-caret.jpg) [Dock](gpui/dec10-todo-properties-gpui-corrected-docked.jpg) [Reset confirmation](gpui/dec10-todo-properties-gpui-corrected-reset.jpg) [Published card](gpui/dec10-todo-properties-gpui-corrected-published.jpg) [Literal Search](gpui/dec10-todo-properties-gpui-corrected-literal-query.jpg)

The next locked launcher `D2F51905FE64D9465E4CDD5EBFE6451A6C791B7901B2A9EACBEA199830831371` passed that sequence with a fresh layout. After Backspace and Dock, Save wrote `todo edit Review work package`. Only the selected slot's query key changed. A second direct Backspace and immediate Save wrote `todo edit Review work packag`, with no other dirty field required to enable Save. Reset restored defaults in the draft, and confirmed Discard left the saved layout bytes unchanged. The Todo store stayed byte-identical. [Last native input](gpui/dec10-todo-properties-gpui-transfer-last-backspace.jpg) [Dock](gpui/dec10-todo-properties-gpui-transfer-docked.jpg) [Direct Save](gpui/dec10-todo-properties-gpui-transfer-direct-save.jpg) [Reset defaults](gpui/dec10-todo-properties-gpui-transfer-reset-defaults.jpg)

The grouped follow-up `4FAD71A5E39DEF0ADDA4F3511B93CEA6D2B7A9FCC425A26BC59A107305AD2932` prompted on Close and Reload immediately after a query-only Backspace. Canceling kept the edit. The resized Dashboard preview allowed a second Backspace followed by selecting Timers immediately. Returning to Todo showed both deletions in the correct field. Confirming Reload restored the saved text and left the layout SHA-256 at `45C543CB36ECE98AFC3F7C365814FD6BEBEEFB7844B064E49CCE1F32DF5544AC`. [Close](gpui/dec10-todo-properties-gpui-pending-close.jpg) [Reload](gpui/dec10-todo-properties-gpui-pending-reload.jpg) [Timers selection](gpui/dec10-todo-properties-gpui-pending-sibling.jpg) [Return to Todo](gpui/dec10-todo-properties-gpui-pending-return.jpg) [Saved text restored](gpui/dec10-todo-properties-gpui-pending-readback.jpg)
## Attached shell and slot Swap

The [paired attached shell and Swap replay](../dashboard/README.md#paired-attached-shell-and-swap) covers sibling Settings, titlebar collapse, compact resize, slot disclosure, direct Swap, Pop Out and Dock, and dirty title Close.

## P019 Dashboard Editor toolbar Jump Mode

| Host | Stock | GPUI |
| --- | --- | --- |
| Attached beside Settings, 1516 × 937 root | [Stock attached](egui/p019-jump-toolbar-attached.jpg) | [GPUI attached](gpui/p019-jump-toolbar-attached.jpg) |
| Detached, 982 × 752 | [Stock native](egui/p019-jump-toolbar-native.jpg) | [GPUI native](gpui/p019-jump-toolbar-native.jpg) |

Both show A–P on the toolbar. Stock also shows an instruction banner and further hints beginning at Q. GPUI wraps controls differently and positions badges differently. Its Jump-enabled checkboxes have a minimum height of 26 px. The stock native title includes a numeric suffix. The [replay receipt](../../../VALIDATION_LOG.md#p019-dashboard-editor-toolbar-jump-mode) records initial focus, fresh activation, draft retention and the differing close behavior.

## P019 Dashboard Editor slot Jump Mode

| State | Stock | GPUI |
| --- | --- | --- |
| Attached, two slots | [Stock attached](egui/p019-jump-slots-attached.jpg) | [GPUI attached](gpui/p019-jump-slots-attached.jpg) |
| First slot collapsed | [Stock collapsed](egui/p019-jump-slots-collapsed.jpg) | [GPUI collapsed](gpui/p019-jump-slots-collapsed.jpg) |
| Native, both expanded | [Stock native](egui/p019-jump-slots-native.jpg) | [GPUI native](gpui/p019-jump-slots-native.jpg) |
| Weather selected | [Stock selected](egui/p019-jump-slots-selected.jpg) | [GPUI selected](gpui/p019-jump-slots-selected.jpg) |

The 982 × 752 unselected editors show Q–ZM across both rows. GPUI allows room for a two-letter disclosure badge and bounds each combo hint to the trigger width with Jump enabled. The compact layouts wrap and clip differently, changing which edge inputs are visible. Stock Weather property hints and Reset change the selected sequence. The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-slot-jump-mode) records the edit, separate activation, menu and confirmation differences, and unchanged layout bytes.

## P019 Dashboard Editor chooser Jump Mode

| State | Stock | GPUI |
| --- | --- | --- |
| Attached Widget type | [Stock attached](egui/p019-jump-chooser-widget-attached.jpg) | [GPUI attached](gpui/p019-jump-chooser-widget-attached.jpg) |
| Scrolled Widget type | [Stock scrolled](egui/p019-jump-chooser-widget-scrolled.jpg) | [GPUI scrolled](gpui/p019-jump-chooser-widget-scrolled.jpg) |
| Native Widget type | [Stock native](egui/p019-jump-chooser-widget-native.jpg) | [GPUI native](gpui/p019-jump-chooser-widget-native.jpg) |
| Native Overflow | [Stock Overflow](egui/p019-jump-chooser-overflow-native.jpg) | [GPUI Overflow](gpui/p019-jump-chooser-overflow-native.jpg) |

Both initial Widget lists show A–F. After the wheel input GPUI badges include a partially clipped `command_history` at the top and `gesture_recent` at the bottom. Stock shows `clipboard_recent` through `frequent_commands`, with a faint unbadged `gesture_cheat_sheet` at the bottom edge. Scroll distance, checkmarks, hint placement and the stock instruction banner still differ. The [paired receipt](../../../VALIDATION_LOG.md#p019-dashboard-editor-chooser-jump-mode) records fresh activation, the stock attached Escape outcome and a separate GPUI pending Timers count replay.

## P019 Dashboard Editor Properties Jump Mode

| State | Stock | GPUI |
| --- | --- | --- |
| Scrolled attached Timers | [Stock attached](egui/p019-jump-properties-attached.jpg) | [GPUI attached](gpui/p019-jump-properties-attached.jpg) |
| Attached Reset review | [Stock attached review](egui/p019-jump-properties-confirm-attached.jpg) | [GPUI attached review](gpui/p019-jump-properties-confirm-attached.jpg) |
| Native Timers | [Stock native](egui/p019-jump-properties-native.jpg) | [GPUI native](gpui/p019-jump-properties-native.jpg) |
| Native Reset review | [Stock native review](egui/p019-jump-properties-confirm-native.jpg) | [GPUI native review](gpui/p019-jump-properties-confirm-native.jpg) |

The attached captures show Show recent completions checked in stock and unchecked in GPUI because the two edits happened in different orders. Both reached count 8 with completions checked before opening the review. Count and Show recent completions received B and C in both hosts. Reset received Q in the scrolled views and ZQ in the full native views. The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-properties-jump-mode) records the stock Rows correction, cancellation, retained Pop Out state and confirmed Timers defaults. Banner, badge position and review layout still differ.

## P019 Dashboard Editor warning recovery

| State | Stock | GPUI |
| --- | --- | --- |
| Overlap without selection | [Stock unselected](egui/p019-jump-warning-unselected.jpg) | [GPUI unselected](gpui/p019-jump-warning-unselected.jpg) |
| Attached with repair selected | [Stock attached](egui/p019-jump-warning-attached.jpg) | [GPUI attached](gpui/p019-jump-warning-attached.jpg) |
| Native before repair | [Stock native](egui/p019-jump-warning-native.jpg) | [GPUI native](gpui/p019-jump-warning-native.jpg) |
| Native after repair | [Stock repaired](egui/p019-jump-warning-repaired.jpg) | [GPUI repaired](gpui/p019-jump-warning-repaired.jpg) |

Both editors show the amber warning and red conflict with Preview unchecked. Selecting `repair` adds J between Compact and Add. Activation moves only the selected slot, clears the messages and makes Save available. Separators and badge placement differ. The [paired receipt](../../../VALIDATION_LOG.md#p019-dashboard-editor-warning-recovery) includes the unchanged pre-Save files and the Quick Tools defaults difference after Save.

## P019 Dashboard Editor Reset review Jump Mode

| Host | Stock | GPUI |
| --- | --- | --- |
| Attached | [Stock attached review](egui/p019-jump-reset-dialog-attached.jpg) | [GPUI attached review](gpui/p019-jump-reset-dialog-attached.jpg) |
| Native | [Stock native review](egui/p019-jump-reset-dialog-native.jpg) | [GPUI native review](gpui/p019-jump-reset-dialog-native.jpg) |

Only Confirm and Cancel have hints. The banner, badge anchors and attached dialog placement differ. The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-reset-review-jump-mode) verified separate keyboard activation and cancellation. The first Escape clears the hints in both frontends. The second closes only the GPUI review and leaves the stock review open.

## P019 Dashboard Editor Remove review Jump Mode

| Host | Stock | GPUI |
| --- | --- | --- |
| Attached | [Stock attached review](egui/p019-jump-remove-dialog-attached.jpg) | [GPUI attached review](gpui/p019-jump-remove-dialog-attached.jpg) |
| Native | [Stock native review](egui/p019-jump-remove-dialog-native.jpg) | [GPUI native review](gpui/p019-jump-remove-dialog-native.jpg) |

The review for `duplicate` exposes only A Remove and B Cancel. Stock places the attached review below the editor and the native review at the upper left. GPUI centers each review in its owning viewport. The instruction banner and edge badges differ. The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-remove-review-jump-mode) verified cancellation and fresh Return removing only Timers, leaving Pinned Commands at (0,1). Neither frontend saved the Dashboard.

## P019 Dashboard Editor Quick Tools Properties Jump Mode

| Host | Stock | GPUI |
| --- | --- | --- |
| Attached, scrolled to bottom | [Stock attached](egui/p019-jump-quick-tools-attached.jpg) | [GPUI attached](gpui/p019-jump-quick-tools-attached.jpg) |
| Native, collapsed slot sections | [Stock native](egui/p019-jump-quick-tools-native.jpg) | [GPUI native](gpui/p019-jump-quick-tools-native.jpg) |

Both native views show B and C for layout, F, O and Y for queries, ZI for Add tool and ZS for Reset. Disabled move arrows have no hint. The stock banner, compact arrow glyphs and inside versus outside badge placement differ. The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-quick-tools-properties-jump-mode) records duplicate queries, the retained edit across Pop Out, checked row actions and immediate keyboard reentry after moving to either edge or removing the last row.

## P019 Dashboard Editor count and toggle Jump Mode

| Panel and host | Stock | GPUI |
| --- | --- | --- |
| Clipboard and Snippets, attached | [Stock Clipboard and Snippets, attached](egui/p019-jump-count-properties-clipboard-attached.jpg) | [GPUI Clipboard and Snippets, attached](gpui/p019-jump-count-properties-clipboard-attached.jpg) |
| Clipboard and Snippets, native | [Stock Clipboard and Snippets, native](egui/p019-jump-count-properties-clipboard-native.jpg) | [GPUI Clipboard and Snippets, native](gpui/p019-jump-count-properties-clipboard-native.jpg) |
| Recent Commands, native | [Stock Recent Commands, native](egui/p019-jump-count-properties-recent-native.jpg) | [GPUI Recent Commands, native](gpui/p019-jump-count-properties-recent-native.jpg) |
| Frequent Commands, native | [Stock Frequent Commands, native](egui/p019-jump-count-properties-frequent-native.jpg) | [GPUI Frequent Commands, native](gpui/p019-jump-count-properties-frequent-native.jpg) |

With the grid scrolled out of view, Show system snapshot receives D. It receives F in the full native editor, after the two count inputs and the two grid inputs. Recent and Frequent Commands each show B for Count. The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-count-and-toggle-jump-mode) records independent edits, the pending Snippets value across Pop Out, focus before checkbox activation and one GPUI focus retry. The stock instruction banner and badge placement differ.

## P019 Dashboard Editor Pinned Commands parent Jump Mode

| Host | Stock | GPUI |
| --- | --- | --- |
| Attached, scrolled | [Stock attached](egui/p019-jump-pinned-properties-attached.jpg) | [GPUI attached](gpui/p019-jump-pinned-properties-attached.jpg) |
| Native, full view | [Stock native](egui/p019-jump-pinned-properties-native.jpg) | [GPUI native](gpui/p019-jump-pinned-properties-native.jpg) |

Both attached panels show B/C, D/E and F/G for the three Choice and Remove pairs. The full native view shows B/C, F/H and J/K, followed by N Add action and P Layout. Toolbar clipping, the instruction banner, glyphs and badge anchors differ. The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-pinned-commands-parent-jump-mode) verified separate activation, exact edits to duplicate missing IDs, keyboard reentry after removal and the ordinary Grid selection.

## P019 Dashboard Editor Pinned Commands chooser Jump Mode

| Chooser | Stock | GPUI |
| --- | --- | --- |
| Action, attached | [Stock Action](egui/p019-jump-pinned-chooser-action-attached.jpg) | [GPUI Action](gpui/p019-jump-pinned-chooser-action-attached.jpg) |
| Action, native | [Stock Action](egui/p019-jump-pinned-chooser-action-native.jpg) | [GPUI Action](gpui/p019-jump-pinned-chooser-action-native.jpg) |
| Layout, native | [Stock Layout](egui/p019-jump-pinned-chooser-layout-native.jpg) | [GPUI Layout](gpui/p019-jump-pinned-chooser-layout-native.jpg) |

The Action list has A Cedar, B Jade and C Linen. Layout shows A Grid and B List. Parent hints are suppressed. The stock banner, badge positions and attached dimensions differ. The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-pinned-commands-chooser-jump-mode) records focus before selection, keyboard and pointer closure behavior, the watched Favorites replacement, the stock attached Escape result and the separate external Actions refresh gap.

## P019 Dashboard Editor Todo Properties parent Jump Mode

| State | Stock | GPUI |
| --- | --- | --- |
| Native hints | [Stock](egui/p019-jump-todo-properties-native.jpg) | [GPUI](gpui/p019-jump-todo-properties-native.jpg) |
| Status focused | [Stock](egui/p019-jump-todo-properties-status-focus.jpg) | [GPUI](gpui/p019-jump-todo-properties-status-focus.jpg) |
| Status open | [Stock](egui/p019-jump-todo-properties-status-open.jpg) | [GPUI](gpui/p019-jump-todo-properties-status-open.jpg) |
| Edited query | [Stock](egui/p019-jump-todo-properties-query.jpg) | [GPUI](gpui/p019-jump-todo-properties-query.jpg) |
| Docked hints, scrolled | [Stock](egui/p019-jump-todo-properties-docked.jpg) | [GPUI](gpui/p019-jump-todo-properties-docked.jpg) |
| Pop Out after query edit | [Stock](egui/p019-jump-todo-properties-rehost.jpg) | [GPUI](gpui/p019-jump-todo-properties-rehost.jpg) |

The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-todo-properties-parent-jump-mode) compares the full native panel with the attached panel scrolled to Properties. Status received F or D respectively. The focus and open views show the separate Return activation. The query and transfer views track edits through Dock and Pop Out. The stock instruction banner, attached dimensions and visible Suggestions row count differ.

All 12 captures use the corrected executable with SHA-256 `8CFBB88C3A2CD365C9C74EAC915BC6266463C9412C1EC4DE7A8C59FA512089A1`. Progress and all three menu badges now sit beside their controls in both GPUI hosts. GPUI overlays the right edge while stock places badges outside.

## P019 Dashboard Editor Todo chooser Jump Mode

| State | Stock | GPUI |
| --- | --- | --- |
| Native Suggestions | [Stock](egui/p019-jump-todo-chooser-suggestions.jpg) | [GPUI](gpui/p019-jump-todo-chooser-suggestions.jpg) |
| Suggestion focused | [Stock](egui/p019-jump-todo-chooser-suggestion-focus.jpg) | [GPUI](gpui/p019-jump-todo-chooser-suggestion-focus.jpg) |
| After Space | [Stock](egui/p019-jump-todo-chooser-suggestion-space.jpg) | [GPUI](gpui/p019-jump-todo-chooser-suggestion-space.jpg) |
| After pointer selection | [Stock](egui/p019-jump-todo-chooser-suggestion-pointer.jpg) | [GPUI](gpui/p019-jump-todo-chooser-suggestion-pointer.jpg) |
| Sort hints | [Stock](egui/p019-jump-todo-chooser-sort.jpg) | [GPUI](gpui/p019-jump-todo-chooser-sort.jpg) |
| Sort after Return | [Stock](egui/p019-jump-todo-chooser-sort-return.jpg) | [GPUI](gpui/p019-jump-todo-chooser-sort-return.jpg) |
| Status hints | [Stock](egui/p019-jump-todo-chooser-status.jpg) | [GPUI](gpui/p019-jump-todo-chooser-status.jpg) |
| Attached Suggestions | [Stock](egui/p019-jump-todo-chooser-attached.jpg) | [GPUI](gpui/p019-jump-todo-chooser-attached.jpg) |
| Scrolled Suggestions | [Stock](egui/p019-jump-todo-chooser-scrolled.jpg) | [GPUI](gpui/p019-jump-todo-chooser-scrolled.jpg) |

All 18 captures use SHA-256 `1B7494A5892EF3D4EEB429C316AB1942826447D6855E62790D1F4EBE3A918C6B`. The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-todo-chooser-jump-mode) shows Suggestions above the native trigger and below the attached trigger. Both scrolled lists show six hints. Stock spans `todo rm` through `todo edit`, while GPUI spans `todo pset` through `todo export`. GPUI is wider. Badge styling and the stock instruction banner differ.

## P019 Dashboard Editor Recent Notes parent Jump Mode

| State | egui | GPUI |
| --- | --- | --- |
| Native parent hints | [Stock](egui/p019-jump-recent-notes-properties-native.jpg) | [GPUI](gpui/p019-jump-recent-notes-properties-native.jpg) |
| Show snippet focused before Space | [Stock](egui/p019-jump-recent-notes-properties-snippet-focus.jpg) | [GPUI](gpui/p019-jump-recent-notes-properties-snippet-focus.jpg) |
| Open Mode focused before Return | [Stock](egui/p019-jump-recent-notes-properties-mode-focus.jpg) | [GPUI](gpui/p019-jump-recent-notes-properties-mode-focus.jpg) |
| Open Mode list | [Stock](egui/p019-jump-recent-notes-properties-mode-open.jpg) | [GPUI](gpui/p019-jump-recent-notes-properties-mode-open.jpg) |
| Pending Count 59 | [Stock](egui/p019-jump-recent-notes-properties-pending-count.jpg) | [GPUI](gpui/p019-jump-recent-notes-properties-pending-count.jpg) |
| Docked with Count 50 | [Stock](egui/p019-jump-recent-notes-properties-docked.jpg) | [GPUI](gpui/p019-jump-recent-notes-properties-docked.jpg) |
| Pop Out after editing Tag | [Stock](egui/p019-jump-recent-notes-properties-rehost.jpg) | [GPUI](gpui/p019-jump-recent-notes-properties-rehost.jpg) |
| Saved layout | [Stock](egui/p019-jump-recent-notes-properties-saved.jpg) | [GPUI](gpui/p019-jump-recent-notes-properties-saved.jpg) |

All 16 captures use SHA-256 `FA884BA05FCA4D6F31E40E127B1C511847106DFB22DF75A7A546745444B4EABB`. The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-recent-notes-parent-jump-mode) matched the four parent hints in each host. GPUI capped Tag at 280 px and displayed the checked snippet tick. Both retained Count 50 and `fixture-tagxy` after Pop Out. GPUI showed restored Tag focus and accepted a direct Save. Stock preserved the values without the same visible focus ring. Control styling, badge placement, the stock instruction banner and attached dimensions still differ.

## P019 Dashboard Editor Recent Notes Open Mode Jump

| State | egui | GPUI |
| --- | --- | --- |
| Native options | [Stock](egui/p019-jump-recent-notes-mode-native.jpg) | [GPUI](gpui/p019-jump-recent-notes-mode-native.jpg) |
| Fill query only focused with Dialog still selected | [Stock](egui/p019-jump-recent-notes-mode-focus.jpg) | [GPUI](gpui/p019-jump-recent-notes-mode-focus.jpg) |
| Fill query only after Return | [Stock](egui/p019-jump-recent-notes-mode-return.jpg) | [GPUI](gpui/p019-jump-recent-notes-mode-return.jpg) |
| Open note panel after Space | [Stock](egui/p019-jump-recent-notes-mode-space.jpg) | [GPUI](gpui/p019-jump-recent-notes-mode-space.jpg) |
| Open note dialog after pointer selection | [Stock](egui/p019-jump-recent-notes-mode-pointer.jpg) | [GPUI](gpui/p019-jump-recent-notes-mode-pointer.jpg) |
| Attached options | [Stock](egui/p019-jump-recent-notes-mode-attached.jpg) | [GPUI](gpui/p019-jump-recent-notes-mode-attached.jpg) |
| Pop Out with the edited draft | [Stock](egui/p019-jump-recent-notes-mode-rehost.jpg) | [GPUI](gpui/p019-jump-recent-notes-mode-rehost.jpg) |

All 14 captures use SHA-256 `6CF47E068FBA821E6A2F2B3AC5959D8A7F20DB5F82D0F7816ACDFCA03887B117`. The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-recent-notes-open-mode-jump) matched A/B/C, focus before selection and the separate keyboard and pointer outcomes. GPUI has a wider trigger and list in both hosts. Badge styling and the stock instruction banner differ. The stock Pop Out capture follows a repeat of the edits after Escape closed the attached editor.

## P102 Dashboard Editor Weather Properties

| State | egui | GPUI |
| --- | --- | --- |
| Configured default | [Stock](egui/p019-jump-weather-properties-default.jpg) | [GPUI](gpui/p019-jump-weather-properties-default.jpg) |
| Use default with a custom URL | [Stock](egui/p019-jump-weather-properties-use-default.jpg) | [GPUI](gpui/p019-jump-weather-properties-use-default.jpg) |
| Docked editor | [Stock](egui/p019-jump-weather-properties-docked.jpg) | [GPUI](gpui/p019-jump-weather-properties-docked.jpg) |
| Pop Out after the URL edit | [Stock](egui/p019-jump-weather-properties-rehost.jpg) | [GPUI](gpui/p019-jump-weather-properties-rehost.jpg) |
| Saved layout | [Stock](egui/p019-jump-weather-properties-saved.jpg) | [GPUI](gpui/p019-jump-weather-properties-saved.jpg) |
| Missing default | [Stock](egui/p019-jump-weather-properties-no-default.jpg) | [GPUI](gpui/p019-jump-weather-properties-no-default.jpg) |
| URL retained after typing a second character | [Stock](egui/p019-jump-weather-properties-no-default-kept-url.jpg) | [GPUI](gpui/p019-jump-weather-properties-no-default-kept-url.jpg) |
| URL refilled for the full location | [Stock](egui/p019-jump-weather-properties-no-default-refilled.jpg) | [GPUI](gpui/p019-jump-weather-properties-no-default-refilled.jpg) |
| Explicitly empty default | [Stock](egui/p019-jump-weather-properties-empty-default.jpg) | [GPUI](gpui/p019-jump-weather-properties-empty-default.jpg) |

All 18 captures use SHA-256 `D8DD7995BA373FC186797326B14BF4873BB0FCCF39714AABABACE89CE8E3F1EB`. The [paired replay](../../../VALIDATION_LOG.md#p102-dashboard-editor-weather-properties) covers the ordinary controls before Weather hint registration. The configured pair retained the custom URL across Use default and both host changes. Stock needed a click in the docked URL field for the replay. GPUI retained input focus. The refilled URL captures show the same final text after different timing, immediate in stock and on blur in GPUI.

## P019 Dashboard Editor Weather Properties Jump

| State | egui | GPUI |
| --- | --- | --- |
| Configured native hints | [Stock](egui/p019-jump-weather-parent-native.jpg) | [GPUI](gpui/p019-jump-weather-parent-native.jpg) |
| Use default focused before Return | [Stock](egui/p019-jump-weather-parent-focus.jpg) | [GPUI](gpui/p019-jump-weather-parent-focus.jpg) |
| Location restored after Return | [Stock](egui/p019-jump-weather-parent-activated.jpg) | [GPUI](gpui/p019-jump-weather-parent-activated.jpg) |
| Docked hints | [Stock](egui/p019-jump-weather-parent-docked.jpg) | [GPUI](gpui/p019-jump-weather-parent-docked.jpg) |
| Pop Out after editing URL template | [Stock](egui/p019-jump-weather-parent-rehost.jpg) | [GPUI](gpui/p019-jump-weather-parent-rehost.jpg) |
| Missing default | [Stock](egui/p019-jump-weather-parent-no-default.jpg) | [GPUI](gpui/p019-jump-weather-parent-no-default.jpg) |
| Explicitly empty default | [Stock](egui/p019-jump-weather-parent-empty-default.jpg) | [GPUI](gpui/p019-jump-weather-parent-empty-default.jpg) |

All 14 captures use SHA-256 `3228B581C373C2A458A1D402E6CB0D52FCFF4836C9C106594486FC637F6C7A5E`. The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-weather-properties-jump) shows how an explicitly empty default keeps Use default while an absent preference lets URL template take C. Stock’s narrower attached layout put Reset at Z, while GPUI showed ZD. The Weather controls matched B/C/D. Badge placement and the stock instruction banner still differ.

## P1.02 Dashboard Editor Quick Tools default persistence

The pre-fix GPUI-only baseline used `target/mux-dashboard-quick-tools-defaults-20261215/baseline-gpui`. Selected Properties showed the five stock query defaults, Preferred columns 3, Visible rows 2 and unchecked Auto Submit controls. An untouched Save left the visited slot with its witness only. The Dashboard SHA-256 was `D50DC3BE606D21EFD92B390431BE91811CEA8DB855A895F140116FD811F60460`; GPUI PID 23164 exited 0. No baseline capture set is linked here.

| State | egui | GPUI |
| --- | --- | --- |
| Selected Quick Tools Properties before Save | [Stock](egui/p019-jump-quick-tools-default-persistence-visit.jpg) | [GPUI](gpui/p019-jump-quick-tools-default-persistence-visit.jpg) |
| Saved selected slot with defaults | [Stock](egui/p019-jump-quick-tools-default-persistence-save.jpg) | [GPUI](gpui/p019-jump-quick-tools-default-persistence-save.jpg) |

The paired replay used the same fast-dev executable in both modes, SHA-256 `C6CC78D70656435249457F607A29E78E12AACB2859D9ECCF1223F3FC1CD5B17D`. Both Dashboard files had pre-Save SHA-256 `206203B76BD3CAEAD2D491D9B97726699DD5659FC6344A697D9BEAA3D27AB7A9`. The saved layouts matched the expected selected-slot defaults while the unvisited slot retained its opaque-only settings object without materializing defaults. Stock saved SHA-256 `9F0A70366BDE56419280F83ECC9AB70A89F2FFE8624C66E054E739FBC1F5ED43`; GPUI saved `2F61CFF5C33FC4A7D6213A077BBDD976CA1E80B7913E2F98FBE8F51D89073C4B`. All three opaque witnesses remained intact. The [validation receipt](../../../VALIDATION_LOG.md#p102-dashboard-editor-quick-tools-default-persistence) records the checked-draft safeguards and full replay details.

## P1.02 Dashboard Editor Tempfiles Properties

Both modes used the stable launcher with SHA-256 `F485A2F090D4323FBD1C0ACECF07E6F8E510135EC7E6D4D88181D2971304A605`. The [paired replay](../../../VALIDATION_LOG.md#p102-dashboard-editor-tempfiles-properties) verified 1 file, 12.5 seconds and a pending 7.5-second minimum through Dock and Pop Out. Both saved the same decoded layout. GPUI restored minimum-field focus. Stock showed no corresponding ring.

| State | egui | GPUI |
| --- | --- | --- |
| Initial values | [Stock](egui/p019-jump-tempfiles-properties-default.jpg) | [GPUI](gpui/p019-jump-tempfiles-properties-default.jpg) |
| Refresh mode choices | [Stock](egui/p019-jump-tempfiles-properties-modes.jpg) | [GPUI](gpui/p019-jump-tempfiles-properties-modes.jpg) |
| Manual mode | [Stock](egui/p019-jump-tempfiles-properties-manual.jpg) | [GPUI](gpui/p019-jump-tempfiles-properties-manual.jpg) |
| Attached after pending minimum edit | [Stock](egui/p019-jump-tempfiles-properties-docked.jpg) | [GPUI](gpui/p019-jump-tempfiles-properties-docked.jpg) |
| Returned to native editor | [Stock](egui/p019-jump-tempfiles-properties-rehost.jpg) | [GPUI](gpui/p019-jump-tempfiles-properties-rehost.jpg) |
| Saved settings | [Stock](egui/p019-jump-tempfiles-properties-save.jpg) | [GPUI](gpui/p019-jump-tempfiles-properties-save.jpg) |
| Live tile after Save | [Stock](egui/p019-jump-tempfiles-properties-tile.jpg) | [GPUI](gpui/p019-jump-tempfiles-properties-tile.jpg) |

The tile captures show the same-process difference. GPUI showed only alpha and stock retained three rows after Save and Refresh. A separate cold stock reopen showed only alpha. Live update timing and styling remain open. The filename prefix follows the existing evidence series. These captures cover ordinary editing, with Jump verification reserved for a separate package.

## P0.19 Dashboard Editor Tempfiles Jump

The [paired Windows replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-tempfiles-jump) used SHA-256 `87E5C96E7D13E18E306ECCD3D233778CB2566F5AE509C7BB476657535D01029B`. The native Throttled panel exposed H Minimum interval and ZG Reset. Auto omitted the minimum and showed ZF Reset. The popup exposed A Auto, B Manual and C Throttled in both hosts. GPUI used a 136 px list and stock used 100 px. Banner and badge styling still differ.

| State | egui | GPUI |
| --- | --- | --- |
| Native Auto without minimum | [Stock](egui/p019-jump-tempfiles-mode-jump-auto.jpg) | [GPUI](gpui/p019-jump-tempfiles-mode-jump-auto.jpg) |
| Native Throttled parent | [Stock](egui/p019-jump-tempfiles-mode-jump-native.jpg) | [GPUI](gpui/p019-jump-tempfiles-mode-jump-native.jpg) |
| Native mode options | [Stock](egui/p019-jump-tempfiles-mode-jump-choices.jpg) | [GPUI](gpui/p019-jump-tempfiles-mode-jump-choices.jpg) |
| Manual focused before activation | [Stock](egui/p019-jump-tempfiles-mode-jump-focus.jpg) | [GPUI](gpui/p019-jump-tempfiles-mode-jump-focus.jpg) |
| Manual retained after direct Auto attempt | [Stock](egui/p019-jump-tempfiles-mode-jump-manual-noop.jpg) | [GPUI](gpui/p019-jump-tempfiles-mode-jump-manual-noop.jpg) |
| Attached parent with minimum 8.5 | [Stock](egui/p019-jump-tempfiles-mode-jump-docked.jpg) | [GPUI](gpui/p019-jump-tempfiles-mode-jump-docked.jpg) |
| Attached mode options | [Stock](egui/p019-jump-tempfiles-mode-jump-attached-choices.jpg) | [GPUI](gpui/p019-jump-tempfiles-mode-jump-attached-choices.jpg) |
| Native after keyboard Pop Out | [Stock](egui/p019-jump-tempfiles-mode-jump-rehost.jpg) | [GPUI](gpui/p019-jump-tempfiles-mode-jump-rehost.jpg) |

The shared chooser also passed a GPUI Recent Notes check in the [native](gpui/p019-jump-tempfiles-mode-jump-notes-native.jpg) and [attached](gpui/p019-jump-tempfiles-mode-jump-notes-attached.jpg) editor. Keyboard selection applied Fill query only and then Open note panel without launching a note. No Dashboard Save or file action ran.

## P0.19 Dashboard Editor parent Jump status

The [paired Windows replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-parent-jump-status) used the locked launcher at SHA-256 `A3C017F96FC0BE34122073C96C35BDA1FFB020EAEF8CE6E99C8E8F39AA8D8B20`. The banner follows the launcher viewport when attached and the editor viewport when native. A second Z preserved the accepted Z in the warning. Backspace restored the ordinary prompt.

| State | egui | GPUI |
| --- | --- | --- |
| Attached parent prompt | [Stock](egui/p019-jump-dashboard-status-attached.jpg) | [GPUI](gpui/p019-jump-dashboard-status-attached.jpg) |
| Attached after Escape | [Stock](egui/p019-jump-dashboard-status-attached-escape.jpg) | [GPUI](gpui/p019-jump-dashboard-status-attached-escape.jpg) |
| Sibling Settings focus | [Stock](egui/p019-jump-dashboard-status-sibling.jpg) | [GPUI](gpui/p019-jump-dashboard-status-sibling.jpg) |
| Native parent prompt | [Stock](egui/p019-jump-dashboard-status-native.jpg) | [GPUI](gpui/p019-jump-dashboard-status-native.jpg) |
| Accepted prefix Z | [Stock](egui/p019-jump-dashboard-status-native-prefix.jpg) | [GPUI](gpui/p019-jump-dashboard-status-native-prefix.jpg) |
| Invalid second Z | [Stock](egui/p019-jump-dashboard-status-native-invalid.jpg) | [GPUI](gpui/p019-jump-dashboard-status-native-invalid.jpg) |
| Prompt after Backspace | [Stock](egui/p019-jump-dashboard-status-native-backspace.jpg) | [GPUI](gpui/p019-jump-dashboard-status-native-backspace.jpg) |
| Dock focused after A | [Stock](egui/p019-jump-dashboard-status-native-focus.jpg) | [GPUI](gpui/p019-jump-dashboard-status-native-focus.jpg) |

Both frontends cleared the banner before fresh Enter docked the editor. GPUI badge tint and anchoring differ from stock. Empty and unavailable warnings were tested in code. Child status belongs to a separate replay.

## P0.19 Dashboard Editor child Jump status

The [paired Windows replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-child-jump-status) used launcher SHA-256 `13077CB8C3374A9921EE0994B93DCC4FCA530949AC39548F356EDC75AAC80BEA`. Each active child displayed its own hints and viewport status. After the initial stock pointer opening failed to establish attached Widget hints, the [stock native Widget chooser](egui/p019-jump-dashboard-child-status-widget-native.jpg) worked. Dock followed by W and fresh Enter established the paired attached state.

| State | egui | GPUI |
| --- | --- | --- |
| Attached Widget choices | [Stock](egui/p019-jump-dashboard-child-status-widget-attached.jpg) | [GPUI](gpui/p019-jump-dashboard-child-status-widget-attached.jpg) |
| Invalid Z | [Stock](egui/p019-jump-dashboard-child-status-widget-invalid.jpg) | [GPUI](gpui/p019-jump-dashboard-child-status-widget-invalid.jpg) |
| Prompt restored by Backspace | [Stock](egui/p019-jump-dashboard-child-status-widget-backspace.jpg) | [GPUI](gpui/p019-jump-dashboard-child-status-widget-backspace.jpg) |
| First Escape leaves Widget open | [Stock](egui/p019-jump-dashboard-child-status-widget-escape.jpg) | [GPUI](gpui/p019-jump-dashboard-child-status-widget-escape.jpg) |
| Attached Remove review | [Stock](egui/p019-jump-dashboard-child-status-remove-attached.jpg) | [GPUI](gpui/p019-jump-dashboard-child-status-remove-attached.jpg) |
| First Escape clears Remove hints | [Stock](egui/p019-jump-dashboard-child-status-remove-escape.jpg) | [GPUI](gpui/p019-jump-dashboard-child-status-remove-escape.jpg) |
| Second Escape in Remove | [Stock](egui/p019-jump-dashboard-child-status-remove-second-escape.jpg) | [GPUI](gpui/p019-jump-dashboard-child-status-remove-second-escape.jpg) |
| Native Pinned Layout choices | [Stock](egui/p019-jump-dashboard-child-status-pinned-native.jpg) | [GPUI](gpui/p019-jump-dashboard-child-status-pinned-native.jpg) |
| Grid selected with chooser open | [Stock](egui/p019-jump-dashboard-child-status-pinned-commit.jpg) | [GPUI](gpui/p019-jump-dashboard-child-status-pinned-commit.jpg) |
| Native Reset review | [Stock](egui/p019-jump-dashboard-child-status-reset-native.jpg) | [GPUI](gpui/p019-jump-dashboard-child-status-reset-native.jpg) |
| Native Tempfiles mode choices | [Stock](egui/p019-jump-dashboard-child-status-tempfiles-native.jpg) | [GPUI](gpui/p019-jump-dashboard-child-status-tempfiles-native.jpg) |
| Throttled selected with chooser open | [Stock](egui/p019-jump-dashboard-child-status-tempfiles-commit.jpg) | [GPUI](gpui/p019-jump-dashboard-child-status-tempfiles-commit.jpg) |

The second Escape left the stock Remove review open and dismissed only the GPUI review. The Pinned and Tempfiles choices cleared the banner while the chooser stayed open. Both Dashboard files remained unchanged. The remaining child routes, scrolling and native special warnings need separate verification.

## P1.02 Dashboard Editor Pinned Query Results Properties

The first paired run used the locked launcher at SHA-256 `2036D20B6293CC1BC5CF4C1E6F0166D123F199F0089A9B1A79DD3F4D14EE8C7F`. The [validation receipt](../../../VALIDATION_LOG.md#p102-dashboard-editor-pinned-query-results-properties) records the selected slot edits and saved layouts. The corrected suggestion repeat used SHA-256 `9F3D7B968C34B8FE662A9E4FC93C0E9AC2DC28F7ABB921FD3008DBDD40E8B93C`.

| State | egui | GPUI |
| --- | --- | --- |
| Attached after Dock | [Stock](egui/p102-pinned-results-attached-dock.jpg) | [GPUI](gpui/p102-pinned-results-attached-dock.jpg) |
| Native initial Properties | [Stock](egui/p102-pinned-results-native-initial.jpg) | [GPUI](gpui/p102-pinned-results-native-initial.jpg) |
| Native pending input | [Stock](egui/p102-pinned-results-native-pending.jpg) | [GPUI](gpui/p102-pinned-results-native-pending.jpg) |
| Native suggestions | [Stock](egui/p102-pinned-results-native-suggestions.jpg) | [GPUI](gpui/p102-pinned-results-native-suggestions.jpg) |
| Native transferred fields | [Stock](egui/p102-pinned-results-native-transferred.jpg) | [GPUI](gpui/p102-pinned-results-native-transferred.jpg) |
| Runtime after Save | [Stock](egui/p102-pinned-results-runtime-after-save.jpg) | [GPUI](gpui/p102-pinned-results-runtime-after-save.jpg) |
| Runtime after cold reopen | [Stock](egui/p102-pinned-results-runtime-cold.jpg) | [GPUI](gpui/p102-pinned-results-runtime-cold.jpg) |
| Pointer Fill to Search | [Stock](egui/p102-pinned-results-runtime-fill.jpg) | [GPUI](gpui/p102-pinned-results-runtime-fill.jpg) |
| Corrected native suggestions | [Stock](egui/p102-pinned-results-corrected-suggestions.jpg) | [GPUI](gpui/p102-pinned-results-corrected-suggestions.jpg) |
| Corrected `foldersize` selection | [Stock](egui/p102-pinned-results-corrected-suggestion-picked.jpg) | [GPUI](gpui/p102-pinned-results-corrected-suggestion-picked.jpg) |

The attached Dock view clips some settings at the available geometry. The native transferred view shows the retained values. GPUI restores the input ring and cursor while stock shows no equivalent ring. The first suggestion captures show the mismatch that prompted a correction. The corrected lists match in order and selecting `foldersize` changes only Query. The first run verified saved selected settings and Fill to Search without History or a launch. The corrected repeat closed without Save.

## P019 Dashboard Editor Pinned Query Results parent Jump

The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-pinned-query-results-parent-jump) used the locked launcher at SHA-256 `FEB007E422A39A52480CBB6ABE0C65FCC353AE6B89CD153DCABCF2925489A177`. The native editors matched the parent hints and focused controls before opening their menus. Manual hid Minimum. The attached views differed in clipping and Reset letters.

| State | egui | GPUI |
| --- | --- | --- |
| Attached clipped | [Stock](egui/p019-pinned-results-parent-attached-clipped.jpg) | [GPUI](gpui/p019-pinned-results-parent-attached-clipped.jpg) |
| Attached Query focused | [Stock](egui/p019-pinned-results-parent-attached-query-focus.jpg) | [GPUI](gpui/p019-pinned-results-parent-attached-query-focus.jpg) |
| Attached Reset focused | [Stock](egui/p019-pinned-results-parent-attached-reset-focus.jpg) | [GPUI](gpui/p019-pinned-results-parent-attached-reset-focus.jpg) |
| Attached Reset review | [Stock](egui/p019-pinned-results-parent-attached-reset-review.jpg) | [GPUI](gpui/p019-pinned-results-parent-attached-reset-review.jpg) |
| Attached Throttled | [Stock](egui/p019-pinned-results-parent-attached-throttled.jpg) | [GPUI](gpui/p019-pinned-results-parent-attached-throttled.jpg) |
| Native Click menu | [Stock](egui/p019-pinned-results-parent-native-click-open.jpg) | [GPUI](gpui/p019-pinned-results-parent-native-click-open.jpg) |
| Native Engine focused | [Stock](egui/p019-pinned-results-parent-native-engine-focus.jpg) | [GPUI](gpui/p019-pinned-results-parent-native-engine-focus.jpg) |
| Native Engine menu | [Stock](egui/p019-pinned-results-parent-native-engine-open.jpg) | [GPUI](gpui/p019-pinned-results-parent-native-engine-open.jpg) |
| Native Manual | [Stock](egui/p019-pinned-results-parent-native-manual.jpg) | [GPUI](gpui/p019-pinned-results-parent-native-manual.jpg) |
| Native Minimum focused | [Stock](egui/p019-pinned-results-parent-native-minimum-focus.jpg) | [GPUI](gpui/p019-pinned-results-parent-native-minimum-focus.jpg) |
| Native Mode menu | [Stock](egui/p019-pinned-results-parent-native-mode-open.jpg) | [GPUI](gpui/p019-pinned-results-parent-native-mode-open.jpg) |
| Native transferred Query | [Stock](egui/p019-pinned-results-parent-native-query-transfer.jpg) | [GPUI](gpui/p019-pinned-results-parent-native-query-transfer.jpg) |
| Native Suggestions menu | [Stock](egui/p019-pinned-results-parent-native-suggestions-open.jpg) | [GPUI](gpui/p019-pinned-results-parent-native-suggestions-open.jpg) |
| Native Throttled | [Stock](egui/p019-pinned-results-parent-native-throttled.jpg) | [GPUI](gpui/p019-pinned-results-parent-native-throttled.jpg) |
| Native parent hints suppressed while Engine is open | — | [GPUI](gpui/p019-pinned-results-parent-native-parent-suppressed.jpg) |

The native transferred Query retained the text in both modes. GPUI restored the input ring and cursor. The stock numeric edit after focus had no visible effect. Both sessions closed without saving the Dashboard. The [child chooser replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-pinned-query-results-child-chooser-jump) covers menu hints. Native disappearance of an eligible trigger remains open.


## P019 Dashboard Editor Pinned Query Results child chooser Jump

The [paired replay](../../../VALIDATION_LOG.md#p019-dashboard-editor-pinned-query-results-child-chooser-jump) used the locked launcher at SHA-256 `A0DF1C5D63413AC95DD719AB25D4A5783730CA2A8EBB13C7119C59F35C44D487`. The native menus verified focus before activation, keyboard selection that kept the menu open, pointer dismissal and two-stage Escape.

| State | egui | GPUI |
| --- | --- | --- |
| Attached Mode hints | [Stock](egui/p019-pinned-results-child-attached-mode-hints.jpg) | [GPUI](gpui/p019-pinned-results-child-attached-mode-hints.jpg) |
| Attached Throttled kept open | [Stock](egui/p019-pinned-results-child-attached-mode-throttled-keep-open.jpg) | [GPUI](gpui/p019-pinned-results-child-attached-mode-throttled-keep-open.jpg) |
| Native Click Fill via pointer | [Stock](egui/p019-pinned-results-child-native-click-fill-pointer-close.jpg) | [GPUI](gpui/p019-pinned-results-child-native-click-fill-pointer-close.jpg) |
| Native Click hints | [Stock](egui/p019-pinned-results-child-native-click-hints.jpg) | [GPUI](gpui/p019-pinned-results-child-native-click-hints.jpg) |
| Native Click Run kept open | [Stock](egui/p019-pinned-results-child-native-click-run-keep-open.jpg) | [GPUI](gpui/p019-pinned-results-child-native-click-run-keep-open.jpg) |
| Native Engine focused | [Stock](egui/p019-pinned-results-child-native-engine-focus.jpg) | [GPUI](gpui/p019-pinned-results-child-native-engine-focus.jpg) |
| Native Engine hints | [Stock](egui/p019-pinned-results-child-native-engine-hints.jpg) | [GPUI](gpui/p019-pinned-results-child-native-engine-hints.jpg) |
| Native Engine kept open | [Stock](egui/p019-pinned-results-child-native-engine-keep-open.jpg) | [GPUI](gpui/p019-pinned-results-child-native-engine-keep-open.jpg) |
| Native Engine pointer closes | [Stock](egui/p019-pinned-results-child-native-engine-pointer-close.jpg) | [GPUI](gpui/p019-pinned-results-child-native-engine-pointer-close.jpg) |
| Native first Escape | [Stock](egui/p019-pinned-results-child-native-first-escape.jpg) | [GPUI](gpui/p019-pinned-results-child-native-first-escape.jpg) |
| Native Mode Auto unchanged | [Stock](egui/p019-pinned-results-child-native-mode-auto-noop.jpg) | [GPUI](gpui/p019-pinned-results-child-native-mode-auto-noop.jpg) |
| Native Mode hints | [Stock](egui/p019-pinned-results-child-native-mode-hints.jpg) | [GPUI](gpui/p019-pinned-results-child-native-mode-hints.jpg) |
| Native Mode Manual kept open | [Stock](egui/p019-pinned-results-child-native-mode-manual-keep-open.jpg) | [GPUI](gpui/p019-pinned-results-child-native-mode-manual-keep-open.jpg) |
| Native second Escape | [Stock](egui/p019-pinned-results-child-native-second-escape.jpg) | [GPUI](gpui/p019-pinned-results-child-native-second-escape.jpg) |
| Native Suggestions hints | [Stock](egui/p019-pinned-results-child-native-suggestions-hints.jpg) | [GPUI](gpui/p019-pinned-results-child-native-suggestions-hints.jpg) |
| Native Suggestions kept open | [Stock](egui/p019-pinned-results-child-native-suggestions-keep-open.jpg) | [GPUI](gpui/p019-pinned-results-child-native-suggestions-keep-open.jpg) |
| GPUI stale suggestion focused | — | [GPUI](gpui/p019-pinned-results-child-stale-focused-row.jpg) |
| GPUI watched suggestion present | — | [GPUI](gpui/p019-pinned-results-child-stale-with-row.jpg) |
| GPUI stale opening retired | — | [GPUI](gpui/p019-pinned-results-child-stale-retired.jpg) |
| GPUI fresh Return reopened current rows | — | [GPUI](gpui/p019-pinned-results-child-stale-fresh-return.jpg) |

Stock's Engine menu showed emoji, folders, Omni and timer. GPUI showed folders and Omni. Both Suggestions menus showed `foldersize`, `folders list` and `folders`. The GPUI watcher retired the focused stale suggestion and preserved the query. Menu placement, tint and accessibility presentation differ. The stock attached Escape closed the editor while GPUI dismissed only the chooser.

## Reset confirmation stock baseline

Stock captures show attached Reset Cancel and Confirm, immediate native Reset with confirmation Off, and both saved defaults after reopen. [Replay](../../../VALIDATION_LOG.md#g23-p102-dashboard-reset-confirmation-stock-baseline)

[onbefore](egui/reset-onbefore.jpg), [onprompt](egui/reset-onprompt.jpg), [oncancel](egui/reset-oncancel.jpg), [ondraft](egui/reset-ondraft.jpg), [onreopen](egui/reset-onreopen.jpg), [offbefore](egui/reset-offbefore.jpg), [offdraft](egui/reset-offdraft.jpg), [offreopen](egui/reset-offreopen.jpg)

### GPUI Reset confirmation

[onbefore](gpui/reset-onbefore.jpg), [onprompt](gpui/reset-onprompt.jpg), [oncancel](gpui/reset-oncancel.jpg), [ondraft](gpui/reset-ondraft.jpg), [onreopen](gpui/reset-onreopen.jpg), [offbefore](gpui/reset-offbefore.jpg), [offdraft](gpui/reset-offdraft.jpg), [offreopen](gpui/reset-offreopen.jpg), [offremove](gpui/reset-offremove.jpg)
