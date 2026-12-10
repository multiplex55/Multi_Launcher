# Dashboard visual baseline

On November 29, 2026, both Windows frontends ran from the same candidate at source commit `e719105abfbe43123a4ff7875b01474395ca612c` and executable SHA-256 `04CDF9995442100A5696F06EB3C487DDEC14918BAAF3D68BB9D05047996AC8D9`. Each capture measures 1516 × 937 physical pixels. Both used the same display and dark theme. The scaling percentage was not independently recorded.

The Dashboard occupied the launcher root at startup with a blank Search field, default layout and no running timers. The disposable settings had both Paste Sequence shortcuts unset. Both candidates opened and closed cleanly.

- [egui default home](egui/default-home.jpg)
- [GPUI default home](gpui/default-home.jpg)

The egui grid fills the area beneath Search and places the compact New Timer button beside the tile heading in the third row. GPUI shows only the supported Active Timers tile, collapses the unused rows, stretches New Timer across its column, and adds a full-width Customize Dashboard action above it. The stock implementation sizes cells from the available viewport and configured grid, including row and column spans. Restore that geometry while retaining stable slot identity, the checked Timer and Quick Tools operations, and working Editor entry routes. The remaining widgets need real content from their existing owners. This pair covers the default blank Dashboard and does not establish Editor parity.

## Configured grid replay

The corrected GPUI candidate built from this checkpoint has executable SHA-256 `03463E150751F1D1A8C1AB5C0B430FD25C46C89C1F473F07FB0D24CFE18C9C8F`. The same fixture and display at 1516 × 937 show the Active Timers tile in its configured third row with New Timer beside the heading. Customize Dashboard remains available as a compact action. Both entry points opened their forms, and the launcher closed cleanly. Unsupported default widgets still leave empty space. Dashboard Editor comparison, mixed spans and compact-window replay remain open.

- [GPUI configured grid](gpui/default-home-reconciled.jpg)

## Recent Notes

On December 1, 2026 the [stock reference](egui/recent-notes.jpg) and [GPUI comparison](gpui/recent-notes.jpg) used dark 1516 × 937 launchers, the same display and a disposable grid with three Recent Notes tiles. The first tile shows two notes with snippets, the second shows one without a snippet, and the third shows one with a snippet. Both Paste Sequence shortcuts were unset. The stock executable SHA-256 was `9931CBAD1438663013A8512019B2103899AA5E5FCCE47457236648324740369E`. The final GPUI executable SHA-256 was `936CD51DFC63B507C292509F7C999809EBC143A12006D3B009E179583263FBE4` over `95e2cedae`.

The captured cards have the same slot order, alias, newest-first note order and configured snippet visibility. GPUI's existing Customize Dashboard action takes a separate row above the grid. Stock initially showed empty cards while Note Search already found both fixture notes. An update through the disposable Notes watcher populated its cards. GPUI populated the configured cards on startup. A separate final GPUI fixture verified all three empty states and their live update when a note arrived.

Panel opened the exact older note while the Dashboard stayed visible. The GPUI editor stayed open while Search showed Hash results and after the query was cleared. Dialog filled `note open active-review` and opened Quick Notes. Query filled the literal `note open ` prefix without opening another editor. The first locked GPUI candidate (SHA-256 `E0464B77126F883A81A04E47227E2501F6DCDCE9C2CB6EF50B221F813BBFF96D`) moved the older note to the top after a checked editor Save. One external append appeared after a subsequent file creation during that replay. The final candidate loaded the same cards and opened Panel and Dialog with both Notes and Omni Search disabled. The direct Dashboard actions remained available and the disabled Notes provider supplied no Search result.

Nextest run `b8451b4a-779b-404e-9190-2c56d974676b` passed all three selected projection, stale activation and Notes owner demand tests.

## Todo card

On December 1, 2026 the [stock Open card](egui/todo-open.jpg) and [GPUI Open card](gpui/todo-open.jpg) used the same 1516 × 937 dark launcher, display and disposable layout. The Todo slot was at row 0, column 2. Alpha was open with priority 3 and tag Work. Beta was done with priority 1 and tag Home. Both Paste Sequence shortcuts were unset. The stock executable SHA-256 was `9931CBAD1438663013A8512019B2103899AA5E5FCCE47457236648324740369E`.

The first GPUI executable (SHA-256 `EAD4A56AF18BBD0F3DA6FAE59783CB1F61111C8AF77D70619956F48CCD4CC05A`) failed at startup with Windows exception `0xc00000fd`. The same executable and profile launched when the test removed only the Todo slot. Deferred card rendering and smaller render builders corrected the failure.

The corrected startup executable (SHA-256 `B85078DAE4A977276103B808E8A9E84DFE34B81A9F004AE1E32F78A429078E3F`) matched the stock filter, summary, progress and row grouping. At priority 0 it showed Alpha, one of two done and one remaining. Raising priority to 2 changed the summary to zero of one done. Completing Alpha at priority 0 removed it from the Open list and changed the summary to two of two done. Only Alpha's `done` field changed on disk. Open todos filled Search with `todo` and opened the retained Todo View with both entries.

The final menu correction (SHA-256 `E3E292C61EAF91C41EDBD23D40E62512A6DB622EA377C533A56EBF4BAF02F781`, over `e9e6c70a1`) applied Done after the popup closed. Beta was the only visible row and the summary stayed at one of two done. [Selecting Work with Done still active](gpui/todo-work-done.jpg) left zero of one done and no rows to show. These session filters left the Todo file byte-identical. Widget-specific Properties and Jump Mode remain open. [Verified per-row Open](#verified-per-row-open-and-checked-editing)

Locked `fast-dev` Nextest run `7347722e-ee6b-4b0f-9d7e-99e31bf644cc` passed both selected library tests. The Dashboard projection test verified totals across status filters and original row indices. The checked toggle test verified exact mutation in both directions, sibling preservation and stale-target refusal.

### Multiple Todo rows with Windows accessibility

The December 10 stable launcher SHA-256 `F8952497F605A4F7E96371551844612247BC7D66C20C443FB1A6EB201183C5B6` used a disposable Todo file SHA-256 `F94797242D684D00D3669A0D2BF7F20158C4F325B2EBE5B73C455F9614021353`. The two open tasks had the same label and distinct IDs, tags and priorities. Stock rendered both rows. Clicking the lower Home row opened the exact Home editor and set the label-based Search text. The Work task above the editing fields is the first item in the task list. Scrolling the editor confirmed priority 1 and tag Home, including with separate distinct-label data. The Todo file remained byte-identical.

The matching GPUI launcher exited during native startup with accessibility active. A diagnostic rerun confirmed the pinned GPUI duplicate node assertion. The startup regression is scoped separately from the per-row Open feature.

- [Stock card](egui/dec10-dashboard-todo-row-egui-list.jpg)
- [Task list above the selected editor](egui/dec10-dashboard-todo-row-egui-task-list.jpg)
- [Stock Search text](egui/dec10-dashboard-todo-row-egui-query.jpg)

The repaired launcher SHA-256 `EA6F19C9536A9E0E47BF69C8488B49625BEB0DBB5CA436AFF0CF062D3E46C528` displayed both rows and closed cleanly. The GPUI launch log recorded accessibility activation. The same Todo file and settings began both runs. [Stock](egui/dec10-dashboard-todo-row-egui-aligned.jpg) [GPUI](gpui/dec10-dashboard-todo-row-gpui-aligned.jpg)
- [Selected Home editor with equal labels](egui/dec10-dashboard-todo-row-egui-home-fields.jpg)

The distinct-label stock replay used Todo file SHA-256 `29AE1530DB0B7E8122D46F4F66AC7FEBFF1B4799B8B2275F1FC5B595B2F7285A`. Clicking the lower row put `Review home package` in the editor and set the launcher query to `todo edit Review home package`. The selected editor showed priority 1 and tag Home. [Card](egui/dec10-dashboard-todo-distinct-egui-list.jpg) [Editing text](egui/dec10-dashboard-todo-distinct-egui-editor.jpg) [Priority and tag](egui/dec10-dashboard-todo-distinct-egui-fields.jpg) [Search](egui/dec10-dashboard-todo-distinct-egui-query.jpg)

The first Dashboard row Open candidate used the stable launcher SHA-256 `0AE2164BC526BD7EE9C10D9115B75884BF7D33C639983D06285063628B8BABBE`. Both modes opened Home from the lower Dashboard row and showed priority 1. GPUI accepted the exact launcher query on its attached route, refused to overwrite the dirty Home draft when Work was selected, retained the draft when Home was selected again, and allowed Cancel. The native route replaced Work with Home in the same popup and Dock retained the selected draft. The launcher query stayed blank on that native route. No edits were saved.

- Row placement [egui](egui/dec10-todo-open-egui-card.jpg) [GPUI](gpui/dec10-todo-open-gpui-card.jpg)
- Exact editor [egui](egui/dec10-todo-open-egui-selected.jpg) [egui priority and tag](egui/dec10-todo-open-egui-fields.jpg) [GPUI](gpui/dec10-todo-open-gpui-selected.jpg)
- GPUI [dirty draft refusal](gpui/dec10-todo-open-gpui-dirty-refused.jpg), [same-draft reuse](gpui/dec10-todo-open-gpui-dirty-retained.jpg), [attached Search](gpui/dec10-todo-open-gpui-query.jpg), [native Home](gpui/dec10-todo-open-gpui-native.jpg), [Dock receipt](gpui/dec10-todo-open-gpui-docked.jpg) and [blank query after native handoff](gpui/dec10-todo-open-gpui-query-after-native.jpg)

### Verified per-row Open and checked editing

The corrected build SHA-256 `930F5A5232EF747FB4E39698B5F1AEAAE90854F910D20A99615DC58F43152636` set the same launcher query in both modes when Open targeted an existing native Todo window. GPUI reused the original HWND, focused Home with priority 1, retained it on Dock, and left the distinct-label fixture byte-identical. The duplicate-label GPUI run changed only the lower Home task's tag to `HomeChecked`. Work and all other keys were unchanged.

The launcher result below `todo edit …` appears in stock and is absent in GPUI. Typing the same query directly reproduces the difference. Track that Search behavior separately from the verified Dashboard-to-editor route.

- Native handoff query [egui](egui/dec10-todo-final-egui-query-after-native.jpg) [GPUI](gpui/dec10-todo-final-gpui-query-after-native.jpg)
- GPUI [exact native Home editor](gpui/dec10-todo-final-gpui-native-home.jpg), [Dock](gpui/dec10-todo-final-gpui-docked.jpg) and [direct typed query](gpui/dec10-todo-final-gpui-typed-query.jpg)
- GPUI [equal-label Home](gpui/dec10-todo-final-gpui-equal-label-home.jpg) and [checked Save](gpui/dec10-todo-final-gpui-equal-label-saved.jpg)

### Typed Todo Edit Search reference

The stock Windows replay on `930F5A5232EF747FB4E39698B5F1AEAAE90854F910D20A99615DC58F43152636` used the same distinct-label Todo fixture and the dark 1516 × 937 launcher. Typing `todo edit Review home package` showed one Todo suggestion. Enter opened the attached editor with Home's text. Pop Out retained the selection and showed priority 1 in the 362 × 292 native window. Closing left the Todo file unchanged and created no history file. [Result](egui/dec10-todo-search-egui-result.jpg) [Enter](egui/dec10-todo-search-egui-editor.jpg) [Native](egui/dec10-todo-search-egui-native.jpg)

The paired stable build `99AD91A135135356D12C2016E866A73843D8035EEE5AD1E1BD796ADBEA2C2EE2` displayed the same suggestion and opened Home with Enter. GPUI Pop Out retained text, priority 1, and Home tags. With an equal-label fixture, clicking the lower Search row also opened Home with priority 1. Both GPUI Todo fixtures remained byte-identical after Close and neither created a history file. Stock shows Work above the selected Home editor while GPUI omits the ordinary task row while editing. Shared Search result border and Todo editor list density remain open for visual reconciliation.

- Typed result [egui](egui/dec10-todo-search-egui-matched-result.jpg) [GPUI](gpui/dec10-todo-search-gpui-matched-result.jpg)
- Attached editor [egui after Dock](egui/dec10-todo-search-egui-matched-editor.jpg) [GPUI after Enter](gpui/dec10-todo-search-gpui-matched-editor.jpg)
- Native editor [egui](egui/dec10-todo-search-egui-matched-native.jpg) [GPUI](gpui/dec10-todo-search-gpui-matched-native.jpg)
- Equal labels [egui rows](egui/dec10-todo-search-egui-duplicate-rows.jpg) [egui selected priority](egui/dec10-todo-search-egui-duplicate-home.jpg) [GPUI rows](gpui/dec10-todo-search-gpui-duplicate-rows.jpg) [GPUI selected Home](gpui/dec10-todo-search-gpui-duplicate-home.jpg)

Stock `todo view` right-click on Home showed Edit Todo and Link note at the selected row. Edit Todo opened Home inline with Work above it and retained the original `todo view` query. Closing preserved the Todo bytes. GPUI currently exposes Edit as a row button. Context menu actions and exact row density remain open. [Stock row menu](egui/dec10-todo-view-egui-row-menu.jpg) [Stock inline edit](egui/dec10-todo-view-egui-row-edit.jpg)

The corrected stable launcher `DCFB41AE867377A1251BBA06A2C3C7866DCDE4A269EACF8AE011610A0729316A` retained the Work row above the Home editor at 360 × 260 attached and at 362 × 292 in the native window. Opening Home from a separate 16-row fixture moved its formerly offscreen text into view while leaving two preceding rows visible. Both Todo files remained byte-identical. The ordinary GPUI row still uses a visible Edit button and a longer priority label. Right-click produced no menu and left the native capture unchanged. [Attached](gpui/dec10-todo-search-gpui-corrected-preceding-row.jpg) [Native](gpui/dec10-todo-search-gpui-corrected-native-row.jpg) [Offscreen reveal](gpui/dec10-todo-search-gpui-offscreen.jpg)

The corrected Windows runner exited 0 on locked Nextest run `49a2e236-cf4e-4f85-8de7-240f8763b839`. All nine focused frontend checks passed, including duplicate-label Search, exact per-row Open, and minimal Todo draft reveal geometry.

On stock `D2F51905FE64D9465E4CDD5EBFE6451A6C791B7901B2A9EACBEA199830831371`, a disposable `ML_NOTES_DIR` provided Cedar schedule and Maple schedule. Choosing Cedar from Home's row context menu immediately appended `@note:cedar-schedule` and one titled Note reference to Home. Work was unchanged and the launcher retained `todo view`. The linked row still offered both notes. Choosing Cedar again left Todo SHA-256 `56B330AC62D73A71DE094D188C9B2D73E5CDFDF490F7AAA125D25DEC92B1EFEB` unchanged. [Note choices](egui/dec10-todo-view-egui-link-menu.jpg) [Linked row](egui/dec10-todo-view-egui-link-applied.jpg) [Menu after linking](egui/dec10-todo-view-egui-linked-menu.jpg)

### Stock card-level Todo creation

On the same `99AD91A135135356D12C2016E866A73843D8035EEE5AD1E1BD796ADBEA2C2EE2` stable launcher, the card-level Open todos control filled `todo view` and opened a separate 320 × 200 attached Todos form. The form shows Persist Tags, New Todo, Tags, Priority and Add. Its lower scroll area contains Clear Completed, Filter and Todo list. The stock run opened the form from a fresh disposable layout with Work and Home already present. [Blank form](egui/dec10-todo-quickadd-egui-blank.jpg) [Lower controls](egui/dec10-todo-quickadd-egui-management.jpg)

With Persist Tags on, entering `Café launch review`, tags `Home, Review` and priority 4, then pressing Enter in New Todo, appended one unchecked entry and preserved the prior two entries. The form stayed open, cleared New Todo, reset priority to 0, and retained the tags. [Text and tags](egui/dec10-todo-quickadd-egui-draft.jpg) [After Enter](egui/dec10-todo-quickadd-egui-added.jpg)

The stock two-card replay on `D2F51905FE64D9465E4CDD5EBFE6451A6C791B7901B2A9EACBEA199830831371` confirmed that collapsing and expanding alone keeps the draft. Clicking Open todos from either the same or a different card reset the authoring fields, kept the Persist Tags toggle and the existing collapsed form, and filled the clicked card's literal query. The second card filled `todo edit Review work package` without opening View Todos. No Todo data changed. [First draft](egui/dec10-todo-quickadd-egui-two-card-first.jpg) [Second card query](egui/dec10-todo-quickadd-egui-two-card-reopen.jpg) [Fields reset](egui/dec10-todo-quickadd-egui-two-card-fields-reset.jpg) [Collapse witness](egui/dec10-todo-quickadd-egui-collapse-witness.jpg) [Same-card reset](egui/dec10-todo-quickadd-egui-same-card-reset.jpg)

### Paired Todo creation and recovery

Both frontends on stable Windows `4FAD71A5E39DEF0ADDA4F3511B93CEA6D2B7A9FCC425A26BC59A107305AD2932` opened the stock-sized 320 × 200 attached Todos form from the same fixture. Enter in the active Priority field appended exactly one `Café launch review` with priority 4 and tags `Home, Review`. The original two entries were identical in both stores. GPUI Tab moved from New Todo to Tags to Priority. After success, text and priority reset and both frontends retained tags. Repeated Return after the GPUI form cleared created no additional row. [Initial stock](egui/dec10-todo-quickadd-egui-matched-first.jpg) [Initial GPUI](gpui/dec10-todo-quickadd-gpui-first.jpg) [Stock priority](egui/dec10-todo-quickadd-egui-matched-priority.jpg) [GPUI priority](gpui/dec10-todo-quickadd-gpui-matched-priority.jpg) [Stock result](egui/dec10-todo-quickadd-egui-matched-added.jpg) [GPUI result](gpui/dec10-todo-quickadd-gpui-matched-added.jpg)

GPUI pointer Add appended one separate fixture and kept the form open. Resize and title dragging worked, collapse alone retained the draft, and Close did not append the unsubmitted text. Opening from the second Dashboard card reset the draft while preserving the collapsed form and Persist Tags, and filled the exact override without opening View Todos. Both the two-card Todo and Dashboard layout files remained byte-identical. [Pointer Add](gpui/dec10-todo-quickadd-gpui-pointer-after.jpg) [Resize](gpui/dec10-todo-quickadd-gpui-resized.jpg) [Expanded draft](gpui/dec10-todo-quickadd-gpui-expanded-draft.jpg) [First-card draft](gpui/dec10-todo-quickadd-gpui-two-card-before.jpg) [Collapsed reopen](gpui/dec10-todo-quickadd-gpui-two-card-collapsed-query.jpg) [Reset form](gpui/dec10-todo-quickadd-gpui-two-card-reset.jpg) [Literal override](gpui/dec10-todo-quickadd-gpui-two-card-literal.jpg)

When a disposable Todo file was replaced with malformed JSON after mounting the form, Add showed the parse error, left the file intact, and kept text and tags. Restoring the exact input bytes allowed a retry that appended one task. With Persist Tags off, the authoring tags cleared after success. [Failed Add](gpui/dec10-todo-quickadd-gpui-retry-error.jpg) [Successful retry](gpui/dec10-todo-quickadd-gpui-retry-success.jpg)

The GPUI controls are 7–20 pixels above the stock controls within the same frame, and the collapsed header keeps the expanded width. Clear Completed, Filter, the editable list and their scrolling remain open. [Stock management area](egui/dec10-todo-quickadd-egui-management.jpg)

### Stock Todo management reference

The same stock binary used a disposable file with one completed fixture and two open tasks. At the default 320 × 200 size, vertical scrolling revealed Clear Completed, its inline Confirm and Cancel, and Filter. Cancel preserved the tasks. `#Home` narrowed the list to Home. Toggling Home twice returned its done state to false. Confirming Clear Completed removed the completed task hidden by the filter and kept both open tasks. [Confirm](egui/dec10-todo-quickadd-egui-management-confirm.jpg) [Cancel](egui/dec10-todo-quickadd-egui-management-cancel.jpg) [Filter](egui/dec10-todo-quickadd-egui-management-filter.jpg) [Toggle](egui/dec10-todo-quickadd-egui-management-toggle.jpg) [After Clear Completed](egui/dec10-todo-quickadd-egui-management-after-clear.jpg)

Inline priority and tags updates changed Home to priority 6 and tags `Home, Review`. A horizontal wheel exposed the Remove button at the right of the row. Remove deleted Home and left Work. [Inline edit](egui/dec10-todo-quickadd-egui-management-edit.jpg) [Horizontal scroll](egui/dec10-todo-quickadd-egui-management-remove-control.jpg) [Filtered result after Remove](egui/dec10-todo-quickadd-egui-management-row-removed.jpg)

A separate stock fixture opened a pending New Todo draft, scrolled to Filter, typed the same text in Filter and pressed Return with Filter focused. The unchanged filter displayed exactly one newly appended task with priority 0 and no tags. [Return from Filter](egui/dec10-todo-quickadd-egui-management-filter-enter.jpg)

Right-clicking the stock row Remove button opened a Link note menu with Cedar and Maple after horizontal scrolling. Selecting Maple added one `@note:maple-schedule` token and a Note reference titled Maple schedule to the witness row immediately. [Remove context menu](egui/dec10-todo-quickadd-egui-management-remove-menu.jpg) [Linked row](egui/dec10-todo-quickadd-egui-management-remove-menu-linked.jpg)

### Paired Todo management and row context

Stable Windows launcher `D15DEC6D1CA510E1ADD6870A8F5F5DFAB6D93C058555532416A034C878EA0886` ran identical fixtures at 1516 × 937 with dark theme and matched frame origins. Quick Add opened at 320 × 200 in both frontends. GPUI now matches the stock top row vertical centers and compact 132 px title width. The smaller title symbols, stronger input focus outlines, missing scrollbar visuals and lower-list row density still differ. GPUI wrapped the stock single-line Home caption at 320 px and its checkbox did not paint or respond at the expected position, even at expanded width. [Stock top](egui/dec10-batch1-todo-quickadd-egui-top.jpg) [GPUI top](gpui/dec10-batch1-todo-quickadd-gpui-top.jpg) [Stock collapsed](egui/dec10-batch1-todo-quickadd-egui-collapsed.jpg) [GPUI collapsed](gpui/dec10-batch1-todo-quickadd-gpui-collapsed.jpg) [Stock filtered row](egui/dec10-batch1-todo-quickadd-egui-filter.jpg) [GPUI filtered row](gpui/dec10-batch1-todo-quickadd-gpui-filter.jpg)

Clear Completed Cancel and Filter left both original files byte-identical. GPUI entered Home priority 6 and tags Home, Review, then removed the completed row hidden by Filter while retaining the unrelated Work row and opaque field. Return from the focused Filter appended one draft, and horizontal scrolling exposed Remove, which removed only that witness. After resize, entering priority 7 and clicking Add directly committed the row change and appended one separate Blur Add witness. [Stock review](egui/dec10-batch1-todo-quickadd-egui-review.jpg) [GPUI review](gpui/dec10-batch1-todo-quickadd-gpui-review.jpg) [Row edit](gpui/dec10-batch1-todo-quickadd-gpui-edit.jpg) [Filter Return](gpui/dec10-batch1-todo-quickadd-gpui-filter-enter.jpg) [Horizontal Remove](gpui/dec10-batch1-todo-quickadd-gpui-remove.jpg) [Blur and Add](gpui/dec10-batch1-todo-quickadd-gpui-blur-add.jpg)

In both frontends, right-clicking Home in the 360 × 260 Todo View offered Edit Todo, Link note, Cedar and Maple. Selecting Cedar immediately wrote the token and titled reference to Home. GPUI Shift+F10, arrows and Return reopened the menu, repeated Cedar without changing file bytes and opened Home in the retained editor. Pop Out and Dock retained that editor and the Work row above it. Stock rows are spaced farther apart and Cedar is a compact clickable title that opens a separate attached Note Editor. The GPUI row still wraps the raw token. [Stock menu](egui/dec10-batch1-todo-view-egui-menu.jpg) [GPUI menu](gpui/dec10-batch1-todo-view-gpui-menu.jpg) [Stock linked row](egui/dec10-batch1-todo-view-egui-linked.jpg) [GPUI linked row](gpui/dec10-batch1-todo-view-gpui-linked.jpg) [Stock Cedar open](egui/dec10-batch1-todo-view-egui-open-linked.jpg) [Keyboard edit](gpui/dec10-batch1-todo-view-gpui-keyboard-edit.jpg) [Native edit](gpui/dec10-batch1-todo-view-gpui-native-edit.jpg) [Docked edit](gpui/dec10-batch1-todo-view-gpui-docked-edit.jpg)

## Stock Temporary Files card

Stock `99AD91A135135356D12C2016E866A73843D8035EEE5AD1E1BD796ADBEA2C2EE2` used an isolated `ML_TMP_DIR`, both Paste Sequence shortcuts unset, and a layout with Temporary Files and neighboring Timers. Refresh displayed Café before Zulu, with the filename in parentheses and a separate Open and Clear for each row. Add opened the existing blank Create Temp File form. Canceling it and Clear all preserved both files. Clear all attributed its destructive confirmation to the Dashboard. [Card](egui/dec10-dashboard-tempfiles-egui-card.jpg) [Add](egui/dec10-dashboard-tempfiles-egui-add.jpg) [Clear all](egui/dec10-dashboard-tempfiles-egui-clear-all.jpg)

The Café row's Clear removed only `temp_Café.txt`, filled the literal `Remove Café` in Search, and reported success. Refresh left Zulu visible and its SHA-256 remained `D4101660446DCC9BDA82E8FBCB847C71012CC5D844AFC56D612097066974E920`. [Row Clear](egui/dec10-dashboard-tempfiles-egui-clear-row.jpg) [Remaining file](egui/dec10-dashboard-tempfiles-egui-remaining.jpg)


### Paired Dashboard Temporary Files

The same `D15DEC6D1CA510E1ADD6870A8F5F5DFAB6D93C058555532416A034C878EA0886` Windows build displayed Café before Zulu. GPUI Add and Clear all Cancel preserved both files. Open handed the exact disposable Café path to the Windows association, Notepad++, and published the literal query Open Café. The controller could enumerate the exact document title; its additional editor binding expired and left the associated editor untouched. Row Clear removed only Café, published Remove Café, and preserved Zulu’s bytes. Confirming Clear all then removed Zulu from the GPUI scratch directory and published Clear temp files. [Stock card](egui/dec10-batch1-tempfiles-egui-card.jpg) [GPUI card](gpui/dec10-batch1-tempfiles-gpui-card.jpg) [GPUI row clear](gpui/dec10-batch1-tempfiles-gpui-clear-row.jpg) [Remaining GPUI row](gpui/dec10-batch1-tempfiles-gpui-remaining.jpg) [GPUI bulk result](gpui/dec10-batch1-tempfiles-gpui-cleared-all.jpg)

Stock uses the configured slot fallback title `fixture-tempfiles` and initially shows no files before Refresh. GPUI uses Temporary Files and paints populated rows earlier. The card row pitch, Create Temp File placement and controls, and the destructive confirmation differ. Stock uses an attached window with a title bar and Confirm before Cancel. GPUI uses the checked dialog with a path/count preview and Cancel before Confirm. [Stock Add](egui/dec10-batch1-tempfiles-egui-add.jpg) [GPUI Add](gpui/dec10-batch1-tempfiles-gpui-add.jpg) [Stock confirmation](egui/dec10-batch1-tempfiles-egui-confirm.jpg) [GPUI confirmation](gpui/dec10-batch1-tempfiles-gpui-confirm.jpg)
