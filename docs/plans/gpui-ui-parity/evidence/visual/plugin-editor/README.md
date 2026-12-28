# Plugin Editor visual reference

## Stock Hash Generator membership

On December 1, 2026 stock egui used the locked Windows artifact `B8841E38D21460C61F01A54A5CDF9FF3028DE83BD62C10D1CDDDD1A346B61C8F`, a dark 1516 × 937 launcher and a disposable explicit plugin membership list. Both Paste Sequence shortcuts were unset. File → Apps → Edit Plugins opened the attached Plugin Settings form. Filter `hash` showed [Hash disabled](egui/hash-disabled.jpg), with its Search option still checked and unavailable. Clicking the membership checkbox immediately added `hash_generator` to the saved list and made the Search checkbox editable in the [enabled state](egui/hash-enabled.jpg). After closing Plugin Settings, launcher Search `hash` showed Open Hash Generator. No generated result was activated in the stock baseline.

## GPUI Hash Generator membership

The locked GPUI candidate over `9d268d293` (SHA-256 `AB873F66367096A6523A257B044A39727CD1F70B889A6D59FD6ADA3CEB4DDCE9`) used the equivalent disposable profile and display. File → Apps → Edit Plugins and Filter `hash` showed [Hash disabled](gpui/hash-disabled.jpg). Launcher Search `hash` had no provider row and Enter opened no utility. Checking Enabled acknowledged a canonical write and immediately projected Open Hash Generator under the unchanged launcher query. The [enabled capture](gpui/hash-enabled.jpg) shows the separate Enabled and Search controls. The file comparison showed only `enabled_plugins` changed. History, Temporary Files and Timers membership stayed present.

Disabling Search capability while Hash remained enabled removed the generated result and kept Ctrl+G usable. Restoring Search showed the provider row again. Selecting that row opened Hash Generator. Disabling Enabled removed the generated row without closing a still-open Hash window. The replay exposed an existing host difference. The retained Plugin Editor remains a full-width launcher scroll child. An attached Hash window can cover its controls until moved. Stock Plugin Editor has an independent window and Pop Out. GPUI floating and native hosting remain open.

After the final disable, explicit egui opened the same GPUI-written profile and showed the unchecked Hash membership and checked unavailable Search control.

Nextest run `46af0af8-5db5-4bd0-8ea1-0b6fd1f56f73` passed checked persistence, installed identity, disabled catalog retention and provisional Search projection within the six selected tests.

## Stock native Plugin Settings

The locked `AB1398ED2CB593C3226B5DBE97328324ABDC2C002304B5A0BFE2A0E11A639F65` artifact used the same dark 1516 × 937 launcher and a disposable profile with Hash enabled. Pop Out from the stock plugin frame opened a separate [542 × 472 native Plugin Settings window](egui/hash-enabled-native.jpg). It retained Filter `hash`, checked Hash membership and checked Search capability. Dock retired the native window and returned to the same filtered row in the attachment.

## GPUI floating Plugin Settings

On December 1, 2026 the first attachment candidate over `3d47f1c1c` built on Windows and passed four focused cases in Nextest `ac9b6fc4-bfe6-452b-b8de-578769d9927c`. The normal File → Apps → Edit Plugins action overflowed the main thread when the first attachment frame rendered. An isolated replay verified Search and the nested menus stayed healthy until Edit Plugins. Moving frame construction into a deferred render element corrected that native failure.

The locked stack-corrected artifact (SHA-256 `6FE803AC2B5CD7B711486ABE9A00B51E95B3B5DF4B94FCBBA95D19CE6BC1E666`) opened the [540 × 440 floating attachment](gpui/hash-enabled-attached-floating.jpg) in the same dark 1516 × 937 launcher. The [stock attached capture](egui/hash-enabled.jpg) uses the available launcher width. GPUI starts with the stock 540 × 440 utility descriptor to leave room for independently open tools. Filter took typed `hash` without changing launcher Search, and checked Enabled acknowledged the change. Dragging and resizing the frame with the pointer left Search anchored. Reopening via File raised the [same resized editor over the still-open Hash window](gpui/hash-enabled-attached-concurrent.jpg) with its filter and saved status intact. Escape closed only Plugin Settings. The next typed character went to launcher Search, and Hash stayed open.

The overlap replay also identified keyboard resize taking the active Plugin Settings shortcut to Hash and the shared resize handler missing Windows arrow names. The corrected locked artifact (SHA-256 `4E31A0922AAB36342F1E0EB36DA94C5723292D02FE387073D0E7AEA84EE4F1D2`) routed Ctrl+Shift+R from the actual Plugin Filter focus to its own grip. Right and Down grew Plugin Settings from 540 × 440 to 556 × 456 while Hash stayed 652 × 472 in the [keyboard overlap capture](gpui/plugin-keyboard-resize-overlap.jpg). Repeating the shortcut and arrows with Hash focus grew only Hash to 668 × 488. Nextest `5a118fc7-b0aa-4e6e-87e1-85f723618056` passed all three selected mount, save and focus cases after the frame and shortcut correction. Native hosting remains the next step.

A hidden-launcher baseline on the locked `4E31A0922AAB36342F1E0EB36DA94C5723292D02FE387073D0E7AEA84EE4F1D2` artifact used a separate disposable profile with Hash disabled and Hide After Run enabled. Stock Window Switch to the owned Character Map window parked the launcher outside the captured monitor. Native Plugin Settings stayed visible with Filter `hash`. Checking Hash Enabled persisted the membership while the launcher stayed parked. Dock restored the same launcher and filtered Plugin Settings attachment, and the native Plugin Settings HWND retired.

## GPUI native Plugin Settings

On December 1, 2026 the locked `B375F611B00F2B972E03FE3BCDD9A3D6F1E5C45F7BD5A8140129B9A5623714C8` candidate opened the same 1516 × 937 dark launcher and delivered the matched [542 × 472 native Plugin Settings](gpui/hash-enabled-native.jpg). Pop Out retained Filter `hash`, its caret and input history. Typing in the popup without clicking yielded `haXsh`; Ctrl+Z returned to `hash`.

Checked Window Switch to an owned Character Map removed the launcher from the visible window list while its independent Plugin Settings HWND stayed open. Native Reload succeeded. Checking Hash Enabled changed only `enabled_plugins` and the launcher stayed hidden. The [stock hidden-launcher replay](#stock-native-plugin-settings) showed the equivalent save and Dock. GPUI Dock retired the same native HWND and restored the original launcher. The next typed letter produced `hYash` at the remembered filter caret and launcher Search stayed blank.

A second Pop Out and native Close retired the exact popup. File → Apps → Edit Plugins reopened the same filter in the remembered native mode. File → Restart in egui then retired both GPUI windows and started one stock process. The stock editor opened native and read the committed Hash membership and Search capability from the same profile.

The first candidate required Reload on a fresh attached open because the File menu was still closing during the initial read. The locked correction (SHA-256 `9931CBAD1438663013A8512019B2103899AA5E5FCCE47457236648324740369E`) scheduled the exact mounted read after menu closure. Fresh attached and fresh remembered native opens both supplied Enabled without Reload. Ordinary launcher Close with the final native popup open retired both HWNDs. Restart retirement also accepts a verified already-gone original HWND while refusing a live mismatch.

Nextest run 55ca8556-bb13-4824-be02-5ab0f79d23c1 passed all five selected exact host, Save receipt, Close and Dock acknowledgement cases.

## Checked Web membership and explicit Google Search

Both modes ran from SHA-256 `8BF7063C83C7673875C07A788B39FA1A280AAF3557DC2BA37087DAA918ED3462` in 1516 × 937 launchers, with identical disposable default-membership profiles, no plugin directories and both Paste Sequences shortcuts unset. Neither replay launched a website.

- Disabling Wikipedia suppressed a fresh query in stock and suppressed the existing query immediately in GPUI. Restoring membership restored a fresh typed result in both. [Stock disabled](egui/dec06-web-wiki-disabled.jpg) · [GPUI disabled](gpui/dec06-web-wiki-disabled.jpg) · [Stock restored](egui/dec06-web-wiki-restored-result.jpg) · [GPUI restored](gpui/dec06-web-wiki-restored-result.jpg)
- Disabling Google membership removed its bare `g` shortcut immediately in GPUI. The stock session kept its cached bare row. Explicit `g orbit` still returned the Google row while Search remained enabled. Re-enabling membership and disabling Search suppressed `g orbit B` in both. [Stock cached row](egui/dec06-web-google-shortcut-cached.jpg) · [GPUI shortcut absent](gpui/dec06-web-google-shortcut-absent.jpg) · [Stock explicit](egui/dec06-web-google-explicit.jpg) · [GPUI explicit](gpui/dec06-web-google-explicit.jpg) · [Stock Search off](egui/dec06-web-google-explicit-blocked.jpg) · [GPUI Search off](gpui/dec06-web-google-explicit-blocked.jpg)
- Stock egui opened disposable copies of the GPUI settings and read back both Wikipedia states. In the final profile, Google membership was enabled and Search unchecked. [Wikipedia off](egui/dec06-web-wiki-disabled-gpui-readback.jpg) · [Wikipedia restored](egui/dec06-web-wiki-restored-gpui-readback.jpg) · [Google Search off](egui/dec06-web-google-gpui-readback.jpg)

The stock run showed a save-conflict toast involving `enabled_plugins`; its final file retained earlier exclusions despite later live checkbox changes. GPUI's checked confirmation and immediate result refresh preserve its admitted state. The panes still differ in attached frame placement, title controls and row layout. The Google explanatory text clips in the GPUI default width and the membership acknowledgement does not indicate the new state.

In the follow-up candidate SHA-256 `3F635A201178EF3809A795154E0E12A4E4A40F9BB12A7D25AB07013C44CF028D`, the complete Google hint wrapped in the default 540-pixel frame. Confirmed membership saves reported Disabled and Enabled distinctly while the separate Search state remained unchecked. The grouped focused launcher run `dd4d0146-1a65-4977-b973-b6cf295317a4` returned exit status 0 with all 32 tests passed. [Wrapped hint](gpui/dec06-web-wrapped-hint.jpg) · [Disabled acknowledgement](gpui/dec06-web-disabled-ack.jpg) · [Enabled acknowledgement](gpui/dec06-web-enabled-ack.jpg)

## Settings Search baseline for exact installed controls

The December 10 Windows baseline used fast-dev launcher SHA-256 `F91E01036C81E12265E2F25175C0E78F7C7BB1A2B10F268E1A099D31C6DC1BEF` and disposable settings with matching SHA-256 `B10318D095A287EEEB3BA4B072FA9AFB2E97829C6625541D405D1AF12C13D9B4`. Both Paste Sequences shortcuts were unset. The source Settings host differed between baseline captures, so those screenshots establish routing behavior.

- Stock `hash enabled` followed by Enter opened Plugin Settings and scrolled to the checked `hash_generator` membership control, leaving Filter blank. [Query](egui/dec10-plugin-exact-egui-enabled-search.jpg) [Focused control](egui/dec10-plugin-exact-egui-enabled-revealed.jpg)
- Stock `hash search` followed by clicking the capability result focused the separate checked Search control in the same row. [Query](egui/dec10-plugin-exact-egui-search-query.jpg) [Focused control](egui/dec10-plugin-exact-egui-search-revealed.jpg)
- GPUI displayed “No available settings match” for both queries. [Enabled](gpui/dec10-plugin-exact-gpui-enabled-baseline.jpg) [Search](gpui/dec10-plugin-exact-gpui-search-baseline.jpg)
- With the isolated launcher always-on-top setting disabled, the controller captured the stock 542 × 472 native Plugin Settings window unobscured. Native Settings remained open. [Exact native focus](egui/dec10-plugin-exact-egui-native.jpg)

The grouped build SHA-256 `F8952497F605A4F7E96371551844612247BC7D66C20C443FB1A6EB201183C5B6` used matching docked settings SHA-256 `72F1DA76CA24B0AC7427E99EA63C2F3D73FFB358350E99A998CDECBE52C052EE`. GPUI Enter from `hash enabled` reached the checked Enabled control. The stock frame spanned the root client; GPUI opened a 540-pixel frame lower in the scroll body. Returning to Settings Search and entering `hash search` with the retained Plugin Settings window open reproduced a duplicate accessibility node panic in GPUI. Exact Search and attached appearance remain open on this candidate.

- Enabled query [egui](egui/dec10-plugin-candidate-egui-enabled-query.jpg) [GPUI](gpui/dec10-plugin-candidate-gpui-enabled-query.jpg)
- Plugin Settings [egui](egui/dec10-plugin-candidate-egui-enabled.jpg) [GPUI](gpui/dec10-plugin-candidate-gpui-enabled.jpg)
- Stock [Search focus](egui/dec10-plugin-candidate-egui-search.jpg)

## Matched attached reveal and existing native focus

Windows launcher SHA-256 `EA6F19C9536A9E0E47BF69C8488B49625BEB0DBB5CA436AFF0CF062D3E46C528` matched the stock attached 1516 × 440 outer frame at x0, y47 and 200 px plugin list. With the previous accessibility failure reproduced as a two-result query over a retained collapsed editor, GPUI remained responsive and focused both exact controls in turn. A matching Filter remained and a conflicting Filter cleared. GPUI settings were byte-identical after both reveals. The only membership change followed an explicit checkbox click and confirmation. Its disabled Search result remained visible with the stock prerequisite and Enter left Settings open. Resize and Dock worked. The stock focus color and neighboring rows still differ, and GPUI keeps a checked Reload control below the list.

- Exact Enabled [egui](egui/dec10-plugin-aligned-egui-enabled.jpg) [GPUI](gpui/dec10-plugin-aligned-gpui-enabled.jpg)
- Two-result Settings Search [egui](egui/dec10-plugin-aligned-egui-search-query.jpg) [GPUI](gpui/dec10-plugin-aligned-gpui-search-query.jpg)
- Exact Search [egui](egui/dec10-plugin-aligned-egui-search.jpg) [GPUI](gpui/dec10-plugin-aligned-gpui-search.jpg) [GPUI with matching Filter](gpui/dec10-plugin-aligned-gpui-search-filtered.jpg)
- GPUI [unavailable Search](gpui/dec10-plugin-aligned-gpui-search-unavailable.jpg) and [resized frame](gpui/dec10-plugin-aligned-gpui-resized.jpg)

The matching native fixture used settings SHA-256 `1D368FBB5C0E1C8F9C593166700E7BD11FEB4481882CED1CB9D17E3CBCD2AAA9`. Stock opened a fresh native Plugin Settings directly. GPUI initially opened attached despite the remembered Pop Out, then manual Pop Out worked. A second Search from native Settings focused the exact separate Search in the same existing 542 × 472 GPUI HWND. Fresh remembered native admission remains open on this artifact. [Stock fresh native](egui/dec10-plugin-aligned-egui-native.jpg) [GPUI existing native](gpui/dec10-plugin-aligned-gpui-existing-native-search.jpg)
- GPUI [collapsed frame](gpui/dec10-plugin-aligned-gpui-collapsed.jpg), [confirmed membership change](gpui/dec10-plugin-aligned-gpui-membership-off.jpg) and [Dock](gpui/dec10-plugin-aligned-gpui-docked.jpg)

## Fresh remembered native destination

Windows launcher SHA-256 `930F5A5232EF747FB4E39698B5F1AEAAE90854F910D20A99615DC58F43152636` used the same isolated native fixture. With native Settings still open, Enter on `hash enabled` created a fresh remembered 542 × 472 Plugin Settings window and focused Hash Enabled. The second query used the same GPUI HWND and focused the separate Search control. No settings values changed in either frontend. GPUI wraps the description at the narrow native width and retains its checked Reload control.

- Fresh exact Enabled [egui](egui/dec10-plugin-final-egui-native.jpg) [GPUI](gpui/dec10-plugin-final-gpui-native.jpg)
- Same GPUI native window [exact Search](gpui/dec10-plugin-final-gpui-native-search.jpg)

## Todo membership baseline

Paired Windows captures show checked membership, stock stale results, GPUI busy refusal and immediate GPUI refresh after closing View Todos. Captures are 1518 × 969 except detached stock captures at 542 × 472. [Replay](../../../VALIDATION_LOG.md#g06-p014-todo-membership-baseline)

| Stock egui | GPUI |
| --- | --- |
| [View](egui/todo-view.jpg), [target](egui/todo-target.jpg) | [View](gpui/todo-view.jpg), [busy refusal](gpui/todo-busy-before.jpg) |
| [Off](egui/todo-off.jpg), [stale](egui/todo-stale.jpg), [cold](egui/todo-cold.jpg) | [Missing Add result](gpui/todo-add-missing.jpg), [off](gpui/todo-off.jpg) |
| [Detached](egui/todo-detached.jpg), [enabled](egui/todo-enabled.jpg) | |

### Corrected GPUI checkbox replay

- [Cold disabled](gpui/todo-cold.jpg) and [busy refusal](gpui/todo-busy.jpg), 1518 × 969
- [Detached reveal lost](gpui/todo-reveal-lost.jpg), [filtered Todo](gpui/todo-filtered.jpg) and [enabled](gpui/todo-enabled.jpg), 542 × 472

### Final rehost reveal

- [Exact detached Todo target](gpui/todo-revealed.jpg) and [Space activation](gpui/todo-space.jpg), 542 × 472
- [Docked Todo target](gpui/todo-docked.jpg), 1518 × 969

## MultiManager Enabled baseline

Stock Windows captures show typed navigation, focus, disabled membership, detached reenable and cold Search readback. They measure 1518 × 969, except the detached captures at 542 × 472. [Replay](../../../VALIDATION_LOG.md#g06-p014-multimanager-enabled-baseline)

- [Typed route](egui/mm-typed.jpg), [focus](egui/mm-focus.jpg), [off](egui/mm-off.jpg), [disabled Search](egui/mm-disabled.jpg)
- [Detached](egui/mm-detached.jpg), [enabled](egui/mm-enabled.jpg), [cold](egui/mm-cold.jpg)

### First GPUI MultiManager Enabled replay

- [Typed route](gpui/mm-typed.jpg), [focus](gpui/mm-focus.jpg), [off](gpui/mm-off.jpg), [disabled Search](gpui/mm-disabled.jpg), [live readback](gpui/mm-live.jpg), 1518 × 969
- [Detached](gpui/mm-detached.jpg), [enabled](gpui/mm-enabled.jpg), [Filter before correction](gpui/mm-filter-before.jpg), 542 × 472

### Corrected remembered MultiManager target

- [Remembered native target](gpui/mm-remembered.jpg), [disabled](gpui/mm-remembered-off.jpg), [enabled](gpui/mm-remembered-on.jpg), 542 × 472
- [Attached target](gpui/mm-attached.jpg), 1518 × 969

## MultiManager capabilities

Stock 1518 × 969 captures show exact capability navigation, the visible toggles off, inherited Search results and cold readback. [Replay](../../../VALIDATION_LOG.md#g06-p014-multimanager-capabilities-stock-baseline)

- [Workspace](egui/caps-workspace.jpg), [first off](egui/caps-first-off.jpg), [window](egui/caps-window.jpg), [hotkeys](egui/caps-hotkeys.jpg)
- [All visible capabilities off](egui/caps-all-off.jpg), [Search commands](egui/caps-commands.jpg), [disabled membership](egui/caps-disabled.jpg), [cold](egui/caps-cold.jpg)

### GPUI MultiManager capabilities

- [Workspace](gpui/caps-workspace.jpg), [first off](gpui/caps-first-off.jpg), [window](gpui/caps-window.jpg), [hotkeys](gpui/caps-hotkeys.jpg)
- [All visible capabilities off](gpui/caps-all-off.jpg), [Search commands](gpui/caps-commands.jpg), [disabled membership](gpui/caps-disabled.jpg), [cold](gpui/caps-cold.jpg)
- [Enabled prerequisite](gpui/caps-prerequisite.jpg), 1518 × 969
- [Detached focus](gpui/caps-detached.jpg), 542 × 472

## Folders and Hot Folder capabilities

Stock 1518 × 969 captures show alias-only and full-path rows, exact Settings targets, disabled membership and cold readback. [Replay](../../../VALIDATION_LOG.md#g06-p014-folders-and-hot-folder-capabilities-stock-baseline)

- [alias](egui/folder-alias.jpg)
- [focus](egui/folder-focus.jpg)
- [show](egui/folder-show.jpg)
- [inert](egui/folder-inert.jpg)
- [watch](egui/folder-watch.jpg)
- [auto](egui/folder-auto.jpg)
- [off](egui/folder-off.jpg)
- [hot](egui/folder-hot.jpg)
- [cold](egui/folder-cold.jpg)

### GPUI Folders and Hot Folder capabilities

[alias](gpui/folder-alias.jpg), [focus](gpui/folder-focus.jpg), [show](gpui/folder-show.jpg), [inert](gpui/folder-inert.jpg), [watch](gpui/folder-watch.jpg), [auto](gpui/folder-auto.jpg), [off](gpui/folder-off.jpg), [hot](gpui/folder-hot.jpg), [cold](gpui/folder-cold.jpg), [attached](gpui/folder-attached.jpg)

## Hot Folder paused membership

Paired Windows captures show explicit Pause, disabled membership, query refresh and the retained Resume control on reopen. [Replay](../../../VALIDATION_LOG.md#g06-p014-hot-folder-paused-membership-replay)

| Step | Stock egui | GPUI |
| --- | --- | --- |
| open | [egui](egui/paused-open.jpg) | [GPUI](gpui/paused-open.jpg) |
| pause | [egui](egui/paused-pause.jpg) | [GPUI](gpui/paused-pause.jpg) |
| off | [egui](egui/paused-off.jpg) | [GPUI](gpui/paused-off.jpg) |
| closed | [egui](egui/paused-closed.jpg) | [GPUI](gpui/paused-closed.jpg) |
| refresh | [egui](egui/paused-refresh.jpg) | [GPUI](gpui/paused-refresh.jpg) |
| on | [egui](egui/paused-on.jpg) | [GPUI](gpui/paused-on.jpg) |
| reopen | [egui](egui/paused-reopen.jpg) | [GPUI](gpui/paused-reopen.jpg) |

## Document utility membership

Stock captures show disabling each provider, the empty membership slice, Table temporarily enabled independently of CSV, and full restoration on cold reopen. [Replay](../../../VALIDATION_LOG.md#g06-p014-document-utility-membership-stock-baseline)

[jsonoff](egui/utility-jsonoff.jpg), [xmloff](egui/utility-xmloff.jpg), [regexoff](egui/utility-regexoff.jpg), [tableoff](egui/utility-tableoff.jpg), [csvoff](egui/utility-csvoff.jpg), [empty](egui/utility-empty.jpg), [tableonly](egui/utility-tableonly.jpg), [restored](egui/utility-restored.jpg), [cold](egui/utility-cold.jpg)

### GPUI document utility membership

[jsonoff](gpui/utility-jsonoff.jpg), [xmloff](gpui/utility-xmloff.jpg), [regexoff](gpui/utility-regexoff.jpg), [tableoff](gpui/utility-tableoff.jpg), [csvoff](gpui/utility-csvoff.jpg), [empty](gpui/utility-empty.jpg), [tableonly](gpui/utility-tableonly.jpg), [restored](gpui/utility-restored.jpg), [cold](gpui/utility-cold.jpg)

## Help, Activity and Markdown Studio membership

Stock captures show exact Settings targets, disabled and restored Search routes, preserved Diagram Studio and cold readback. [Replay](../../../VALIDATION_LOG.md#g06-p014-help-activity-and-markdown-studio-membership-stock-baseline)

[sibling](egui/membership-search-sibling.jpg), [markdownonresult](egui/membership-search-markdownonresult.jpg), [markdownoff](egui/membership-search-markdownoff.jpg), [helponresult](egui/membership-search-helponresult.jpg), [helpoff](egui/membership-search-helpoff.jpg), [coldon](egui/membership-search-coldon.jpg), [coldoff](egui/membership-search-coldoff.jpg), [activityonresult](egui/membership-search-activityonresult.jpg), [activityoff](egui/membership-search-activityoff.jpg)

### GPUI Help, Activity and Markdown Studio membership

[sibling](gpui/membership-search-sibling.jpg), [markdownonresult](gpui/membership-search-markdownonresult.jpg), [markdownoff](gpui/membership-search-markdownoff.jpg), [helponresult](gpui/membership-search-helponresult.jpg), [helpoff](gpui/membership-search-helpoff.jpg), [coldon](gpui/membership-search-coldon.jpg), [coldoff](gpui/membership-search-coldoff.jpg), [activityonresult](gpui/membership-search-activityonresult.jpg), [activityoff](gpui/membership-search-activityoff.jpg)

## Local Convert Panel

[egui off](egui/local-convert-off.jpg) · [egui on](egui/local-convert-on.jpg) · [GPUI off](gpui/local-convert-off.jpg) · [GPUI on](gpui/local-convert-on.jpg)

Both show the same target between Color Picker and Crop. GPUI adds a reload button and save feedback. Neighboring membership boxes are absent in GPUI. [Replay](../../../VALIDATION_LOG.md#g06-local-utility-membership)

## Local utility membership replay

ASCII Art, Emoji, Lorem and QR captures show disabled, restarted and restored controls in both frontends. Files follow `local-<id>-<off,cold,on>.jpg` in each directory. [Replay](../../../VALIDATION_LOG.md#local-utility-membership-paired-replay).

[egui](egui/) · [GPUI](gpui/)

## File dialog membership

The paired local-dialog captures show Settings navigation and checked membership changes. [Replay](../../../VALIDATION_LOG.md#g06-file-dialog-membership) records the exact coverage and the filter selection discrepancy. Cold restart and full visual acceptance remain open.

### GPUI filter selection correction

[Triple-click replacement](gpui/local-dialog-filter-triple-after.jpg) pairs with the earlier filter discrepancy. [Selection evidence](../../../VALIDATION_LOG.md#single-line-triple-click-selection) records the native replay and focused tests.

### Image and tool membership

The local-tool captures show paired membership changes and cold readback. [Replay](../../../VALIDATION_LOG.md#g06-image-and-tool-membership) covers the DropCalc search result and refresh timing.

### Recovery and system membership

The local-recovery and local-system captures show paired membership changes, restart and restoration. [Replay](../../../VALIDATION_LOG.md#g06-recovery-and-system-membership) records Settings search and refresh differences.

### Pointer and session membership

The 14 stock captures under `egui/local-pointer-*.jpg` show the search result, disabled controls and restored membership. GPUI replay remains pending. [Receipt](../../../VALIDATION_LOG.md#g06-pointer-and-session-membership).
