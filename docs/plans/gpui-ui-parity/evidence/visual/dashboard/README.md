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
