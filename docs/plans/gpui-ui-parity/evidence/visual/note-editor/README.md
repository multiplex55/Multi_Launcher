# Note Editor visual evidence

On November 29, 2026, the locked Windows GPUI candidate built over `b81072a3f` at SHA-256 `76B449648202D3E7A3C87B87453A9FC2FE2A36B4BB3470DEA07E4B950DAD2CDD` opened the same synthetic note as the [Quick Notes replay](../quick-notes/README.md). The dark launcher measured 1516 × 937 physical pixels. The attached Note Editor was approximately 420 × 320 pixels. Both Paste Sequence shortcuts were disabled.

From Launcher Search `note`, select **edit notes** and click **Open** next to the synthetic note. The corrected render path displayed the exact heading and body. Split exposed the Markdown source alongside the rendered content. This replay left the draft unsaved.

- [GPUI Render](gpui/render.jpg)
- [GPUI Split](gpui/split.jpg)

A matched stock capture and checked native Note Editor window transitions remain open.

The stock egui baseline used the same executable and Markdown fixture, with Search `note open synthetic quick note` and the exact note result. Stock groups Pop Out, Save and view controls above the note, and widens the frame for Split. The source and preview sit side by side. The stock toolbar also exposes Find, Open Externally, details and outline actions.

- [Stock Render](egui/render.jpg)
- [Stock Split](egui/split.jpg)

The grouped GPUI candidate built over `2cc4eb149` used SHA-256 `3A213B00C7E98C9C80C34CC2223DE35A99F7E4BCFBB930FEC796A0A09716B2DE`. Pop Out, Save and mode selection now share the top toolbar. The Windows replay switched Render to Split, with source left and preview right. The attached frame remained approximately 420 × 320, and the Text area reached into the Close row at that height. Compact Split sizing and native transitions remain open.

- [Grouped GPUI Render](gpui/render-grouped.jpg)
- [Grouped GPUI Split](gpui/split-grouped.jpg)

The bounded Split candidate built over `0d85446e8` used SHA-256 `38C09DB23A042CB35CF72B156FF4FDB82422162A05019C9905400ABF526E11A8`. At approximately 420 × 320 pixels, Markdown and preview stayed above Close. A dirty Split draft survived Pop Out and Dock, with the native window retiring on Dock. Close then exposed the scoped Discard decision and the synthetic source file retained its original content.

- [Bounded GPUI Split](gpui/split-bounded.jpg)

The same bounded Split artifact also verified native-parent Open and Save. From popped-out Quick Notes, Open activated a separate Note Editor for the exact synthetic row while leaving Quick Notes open. In Edit, Save persisted a synthetic new paragraph to the expected fixture file. Closing the editor showed the updated content in Quick Notes. Filtering on the new paragraph and reopening the note read the saved source. The disposable note was restored after the launcher exited.

- [Native Note Editor after Save](gpui/native-parent-save.jpg)

## Stock Outline capture with working Windows input

On December 4, 2026 the verified Windows candidate at SHA-256 `6ACED752B967E839BE78E08C1FD11D99BF3A941CEFE2E3856C0D61E1C5DA1D98` ran explicitly with egui. The disposable dark profile fixed the launcher position and requested 1516 × 937, started with Outline open, and disabled both Paste Sequence shortcuts. The captured outer windows measured 1518 × 969 for the launcher and 422 × 352 for the native child. The diagnostic did not independently measure DPI. The fixture note contained duplicate Café headings and a nested branch.

Search opened the exact synthetic note. Split widened the attached editor and exposed the left Outline, source and preview. Right-click in the source showed Markdown, Insert link, Insert image, Link todo and Insert tag. Escape dismissed the menu. Pop Out opened a separate native Note Editor with Split and Outline retained. Dock returned the editor to the launcher and retired the child. The note hash remained unchanged.

- [Stock attached Split source menu](egui/outline-split-source-menu.jpg)
- [Stock native Split with Outline](egui/outline-native-split.jpg)

These captures establish the stock reference and restore a usable screenshot and pointer path. The consolidated current-candidate GPUI comparison remains open.

## Stock Details with Aliases and Backlinks

The December 4, 2026 egui candidate `6ACED752…` used a dark fixed-position launcher, an observed 1518 × 969 outer capture, and three synthetic notes. Parity Anchor began with two aliases, four hash tags, a missing wiki link, a resolved wiki link, two HTTPS labels, and the reference `@todo:parity-todo`. The profile set the More threshold to three and enabled Aliases and Backlinks. Both Paste Sequence shortcuts were disabled. The initial editor reached about 1427 × 559 within the launcher after stock Details expanded its content. DPI was not measured independently in this preflight.

From the [Browse menu](../quick-notes/README.md#stock-browse-menu-with-details-fixture), Manage aliases opened the retained editor over the launcher. Stock displayed Tags, horizontal grouped alias controls, Add alias, Links, then Backlinks. Linked Todos showed the synthetic Todo. Related Notes showed Parity Peer with the wiki-link reason and snippet. Mentions showed the referenced Todo for this fixture. The two captured tabs precede fixture mutation.

- [Stock Details and Linked Todos](egui/details-fixture-linked-todos.jpg)
- [Stock Details and Related Notes](egui/details-fixture-related-notes.jpg)

In Edit, typing a synthetic body marker and adding the Unicode alias Élan Added saved both to the exact Parity Anchor file. Quick Notes reflected the new alias. The other two note hashes matched seed bytes. The owned process retired and the untouched fixture seed is available for the grouped dual-frontend replay. This preflight is stock-only evidence.

## Paired candidate Details crash and stock Todo destination

The `e02a8d069` candidate at SHA-256 `70ADFF130FEA88ADB1EAD88B2703E0429B784AA3E04A6309B6805C355224E107` used the [paired Browse settings and fixture](../quick-notes/README.md#paired-browse-and-row-menu-on-the-alias-checkpoint). In egui, Backlinks → Linked Todos → Open displayed the exact synthetic task as an inline editor in a separate attached **View Todos** window. The source Note and Quick Notes remained open. [Stock Todo destination](egui/details-fixture-todo-editor-open.jpg)

The same GPUI executable terminated with the duplicate accessibility node diagnostic when Manage aliases opened Parity Anchor. A subsequent launch opened notes with zero and one aliases. Opening Parity Anchor directly reproduced the same class of failure. An isolated run with the default view set to Edit also reproduced it with rich preview out of the render path. All paired anchor and diagnostic note files retained their initial SHA-256 `EFFE9AA2AF364C49F295FFD032BC644671DB6E48B804CB1169C311244837A715`. The paired Details images, successful two-alias replay and final grouped Notes acceptance remain open.

### Corrected Alias and Split replay

The grouped correction candidate SHA-256 `8D4D28723EFC124902D9BA2218DDDF3EE3B4AA029DBB7C6A7F5BF611DD2C7747` opened the two-alias fixture without the accessibility panic through both the direct dashboard route and Quick Notes Manage aliases. The untouched replay retained both original aliases and its initial note hash. At the compact attached width, the rename inputs could still collapse. Resizing exposed both working fields and the Details Links. On this candidate a stock-order source context menu opened in Split and Escape dismissed it. The native Split window retained a dirty body edit and Details through Pop Out and Dock, and Dock retired the native child. The capture recorded an invalid-window-handle warning during the round trip despite the observed successful Dock.

After docking, Add alias saved the same Unicode alias and pending body marker used in the stock reference. The GPUI and stock result files were byte-identical at SHA-256 `C46637EF893DA2504BC0FF1A2A5B1FFF04B1434902454F74352033643F59545A`.

- [Manage aliases in the compact original fixture](gpui/corrected-manage-aliases-pristine.jpg)
- [Resized Split source menu](gpui/corrected-details-split-source-menu.jpg)
- [Native dirty Split and Details](gpui/corrected-native-dirty-split.jpg)
- [Checked Alias save after Dock](gpui/corrected-alias-saved.jpg)

Compact alias inputs, stock editor font and sizing controls, and native geometry require further reconciliation. The current GPUI Backlinks destination and full Notes acceptance remain open.

### Stock Todo entry and scroll reference

The same stock candidate `70ADFF13…` opened the exact synthetic task from the Dashboard in a fresh copy of the Notes fixture. The 360 × 260 attached View Todos kept Sort, Filter and the bottom Close / Pop Out row fixed as the Tasks editor scrolled. The top showed Text and Priority. The lower scroll position exposed the stock Link note picker and Save / Cancel. [Stock editor top](egui/todo-exact-editor-top.jpg) · [stock lower controls](egui/todo-exact-editor-bottom.jpg)

Pop Out produced a stock native window named `View Todos — 1`. Two screenshot-only captures showed a blank content area, and the accessibility query exposed only system chrome. This run verifies the attached editor and its scrolling. The content of the native stock editor and Dock remain open for matched replay. The source note and Todo store matched their untouched fixture hashes.

### Unobstructed stock native Note and Todo

Explicit egui on the same `70ADFF13…` candidate used a fresh copy of the dark Notes fixture with the original timestamps and both Paste Sequence shortcuts unset. The attached launcher capture measured 1518 × 969. In Split, A+ increased text size in source and preview without resizing the Details controls. The expanded attached editor popped out at the configured compact size, with outer bounds of 422 × 352 and the title `Note editor #1`. Dock retired the child and kept Split and the larger text.

The launcher visibly overlaid the native Note child and produced the same apparent blank content previously observed for Todo. Minimizing the fixture launcher through its own window chrome exposed each native child for screenshot and pointer input. Launching the fixture outside the build sandbox was also necessary on this run because the sandboxed stock process received access denied when checking the current virtual desktop. Both findings apply to this candidate and controller session. DPI was not measured independently.

Backlinks → Linked Todos → Open mounted the exact Todo editor. Native `View Todos — 1` measured 362 × 292. Sort, Filter and Close / Dock remained fixed when the Tasks editor scrolled. At the lower scroll position, Select existing note opened above its anchor with Parity Anchor, Parity Mention and Parity Peer in order. Choosing Peer appended `@note:parity-peer` to the draft. Dock retired the native child and retained the draft under the same Note. Cancel returned to the list, and the three note files and Todo store matched the untouched hashes. The pointer drag attempt produced no observed change to Priority.

- [Attached Split after A+](egui/stock-note-split-font-plus.jpg)
- [Native compact Note with Details](egui/stock-note-native-compact-clear.jpg)
- [Native exact Todo editor](egui/stock-todo-native-exact-clear.jpg)
- [Native Todo Link note popup](egui/stock-todo-native-link-picker.jpg)

### Same-candidate Notes and Todo reconciliation

Explicit egui and GPUI used the same locked fast-dev Windows executable, SHA-256 `3912B901D56301FA7853CEFB9BDB846D75623534625B00BA7C9AA21370969446`, on separate byte-identical fixture copies. Settings SHA-256 was `CFC0A0300CB779A7008DAE79EC49E5688BE1C254DE4DB3C1B143583C8367E77C`. Both attached captures measured 1518 × 969 at the same screen origin, (77, 70), with the dark theme, the configured 1516 × 937 launcher and 420 × 320 Note defaults, and both Paste Sequence shortcuts unset. Notes retained seed bytes and timestamps before launch. DPI was held by using the same monitor and was not independently measured.

GPUI opened Parity Anchor at its configured compact size and displayed independent Details scrolling. A resize brought the attached Note frame to approximately 1427 × 558, matching the stock frame size for the fixture. Both Split views increased source and preview type after A+. GPUI Ctrl+− reversed the increment. Both right-click source menus showed Markdown, Insert link, Insert image, Link todo and Insert tag in order, and Escape dismissed them. GPUI collapse and expand preserved the expanded size and source keyboard focus. A synthetic dirty marker survived native Pop Out and Dock. The collapsed title-bar Close reopened the editor for the dirty decision, and Discard returned to Search.

Both frontends showed the exact Todo in Mentions. GPUI Related Notes opened the exact Parity Peer editor while retaining Parity Anchor. GPUI opened the exact attached Todo editor and Link note appended the selected Peer to its draft. The initial GPUI scroll position obscured Text and part of Priority. Stock showed Text and Priority first. GPUI Pop Out from the dirty Todo and Open from a native Note both refused the native handoff. The dirty attached Todo remained usable and Cancel returned to the list. Stock opened the 362 × 292 native Todo directly from a native Note, and Dock returned the exact editor to its launcher while leaving the Note native.

At comparable attached frame dimensions, stock began at (17, 47) within its launcher and GPUI at (29, 157). GPUI wrapped the two alias groups, used a muted preview link color, and varied in toolbar spacing, typography, row density, tab states and menu geometry. The stock Note child measured 422 × 352, and the GPUI child measured 1906 × 1052 with the same visible title. The latter preserved the dirty source and retired after Dock. The fixture anchors, peers, decoys and Todo stores retained the exact initial bytes after both processes exited. The visible discrepancies and refused routes remain acceptance work for the correction candidate.

| State | egui | GPUI |
| --- | --- | --- |
| Split, Mentions, after A+ | [Capture](egui/reconcile-egui-note-split-font-plus.jpg) | [Capture](gpui/reconcile-gpui-note-split-font-plus.jpg) |
| Split source menu | [Capture](egui/reconcile-egui-note-split-menu.jpg) | [Capture](gpui/reconcile-gpui-note-split-menu.jpg) |
| First native Note size | [422 × 352](egui/reconcile-egui-note-native-compact.jpg) | [1906 × 1052 with dirty source](gpui/reconcile-gpui-note-native-dirty-wrong-size.jpg) |
| Exact Todo from native Note | [Opened](egui/reconcile-egui-todo-inherited-native.jpg) | [Refused](gpui/reconcile-gpui-note-native-todo-refused.jpg) |

[GPUI compact attached Note](gpui/reconcile-gpui-note-compact.jpg) · [GPUI collapsed dirty Close decision](gpui/reconcile-gpui-note-dirty-title-close.jpg) · [GPUI Todo Pop Out refusal](gpui/reconcile-gpui-todo-popout-refused.jpg)

### Correction replay and egui readback of GPUI Todo Save

The grouped GPUI correction candidate SHA-256 `A516AD210026AD679C0719980AD2EDF157F0E377C1926F096CBDD19A44A39FF6` ran on a fresh copy of the same fixture. At the paired attached width both Alias groups fit on one row, the active Backlinks tab used the blue selection color, and the Split preview links were legible. The separate Note window opened at 422 × 352 and docked back to its original attached size. Its initial desktop position still differed. At this compact native size the Details content clipped before Links or the preview. A wheel attempt there produced no visible movement. The larger native presentation reached Backlinks normally.

The exact Todo initially scrolled past Text when opened from the attached Note. Native Note-origin Open still refused the inherited child. Ordinary clean Todo Pop Out worked and produced a 362 × 292 window. Native Edit showed Text first and dragging Priority changed the unsaved value from 1 to 45. Dirty Dock refused and retained 45, while Cancel restored 1. A subsequent clean Dock reported that the launcher could not be focused. Ordinary dirty Pop Out reported a Filter-state transfer error. Source investigation traced that mislabeled error to the Priority input's numeric mask and identified a separate premature GPUI active-state requirement on the native Note-origin route. Both paths require replay after correction.

On this candidate, GPUI saved the exact Todo with `@note:parity-peer`, one typed Note reference, priority 1, tag `parity` and its original stable ID. Parity Anchor's Backlinks refreshed while the launcher remained open. A sequential egui launch using the same executable and saved profile showed the task in the Dashboard and Parity Peer's Linked Todos with the reason `todo linked to note`. The final Todo SHA-256 `BFEEAB96520EB12A30DE832FAAE1516A50AE98EE3E77FBCCC63762DB4B1E98B0` matched before and after stock readback. All three Note files matched the untouched fixture bytes.

- [Corrected wide Alias layout and Split link contrast](gpui/corrected-reconciliation-note-links-wide.jpg)
- [Corrected native Note dimensions](gpui/corrected-reconciliation-note-native.jpg)
- [Native Todo Priority drag](gpui/corrected-reconciliation-todo-native-priority.jpg)
- [Mislabeled dirty Todo transfer refusal](gpui/corrected-reconciliation-todo-filter-refusal.jpg)
- [egui recognizes the GPUI-saved Todo reference](egui/corrected-reconciliation-egui-todo-save-readback.jpg)

### Compact Details and exact Todo host transfers

Locked candidate `5829A7A2…` showed the preview beneath an independently scrollable Details strip in the 422 × 352 native Note. Scrolling exposed the exact Todo Open action without resizing. The resolved Todo opened a native 362 × 292 editor with Text, Priority and Tags visible. From the attached Note, opening the same Todo showed Text first. Ordinary dirty Pop Out retained the edited Text and Ctrl+Z restored the previous text after activating that field in the native editor. The native Link note popup opened above its anchor and Escape returned to the trigger.

Candidate `4D7323F5…` staged Todo Dock focus before launcher activation. The Todo opened from the compact native Note, accepted a Priority drag to 25, and docked with Priority 25 retained. The native Todo retired while the source Note stayed native. Candidate `A95FCDC5…` also raised an already attached Todo from a native Note, retained its previous dirty Priority 20, and completed clean Dock after Cancel.

Dirty Dock after an ordinary Pop Out exposed a distinct repeated-transfer defect on `A95FCDC5…`. The original Priority input used the transferable configuration, while the reconstructed input acquired the stock Kit numeric mask after its first native render. Kit correctly refused that editor representation on the second transfer. Cancel restored the persisted Priority 1 and clean Dock then succeeded. All three Note files and the Todo store matched their seeds after the three replay processes retired.

- [Compact native Details scrolled to the Todo](gpui/native-transfer-note-compact-scrolled.jpg)
- [Exact native Todo opened from the Note](gpui/native-transfer-todo-exact-inherited.jpg)
- [Exact attached Todo initially exposes Text](gpui/native-transfer-todo-attached-text-first.jpg)
- [Dirty Todo draft after Pop Out](gpui/native-transfer-todo-dirty-popout.jpg)
- [Dirty inherited Todo after Dock](gpui/native-transfer-todo-dirty-docked.jpg)
- [Native Note raised the already attached dirty Todo](gpui/native-transfer-todo-existing-attached.jpg)

### Paired Outline and Find in Split

Both frontends ran the locked `A95FCDC5…` executable sequentially with separate copies of the Notes fixture. The attached launcher captures measured 1518 × 969 at (77, 70). Both Note frames were about 1427 × 558 with Details hidden, Split active and Outline width 180. Selecting Café second, pressing Ctrl+F, typing `sentinel` and pressing Enter reached 2/2 in both. egui showed the entire selected source line and the highlighted preview row. GPUI showed the same active preview row while the source selection remained clipped at the bottom. Stock kept its Find controls in a compact left-aligned row and showed a blue selected Outline row. GPUI used a full-width Find field and denser Outline rows.

Selecting Café first while Find was active kept the exact second preview match. Move down carried the nested subtree after Café second in source, preview and Outline. One Ctrl+Z from the source restored the original order in both frontends. The notes and Todo stores remained byte-identical to the seed files.

- [egui source and preview at Find result 2/2](egui/paired-outline-egui-find-second.jpg)
- [GPUI source and preview at Find result 2/2](gpui/paired-outline-gpui-find-second.jpg)

### Corrected Find and repeated Todo transfer

The locked `AE2EFEDA…` GPUI candidate used the same seed documents and launcher dimensions. In the resized Split editor, Ctrl+F, `sentinel`, and Enter showed 2/2 with the full source line above the bottom edge, matching the active preview row and retaining query focus. Right-click opened the source menu and Escape dismissed it. The source reveal is limited by the available remaining lines in this fixture. The attached frame still starts below the stock placement.

The rendered task label in the ordinary preview opened the exact Todo editor in the attached host. A pointer drag raised Priority from 1 to 43. Pop Out and then Dock both retained 43 on that draft and retired the native Todo after Dock. Cancel restored Priority 1. The same rendered link in a native Note opened an independent native Todo at 362 × 292, with the exact Text and Priority 1. The isolated launcher exited 0 and all three Markdown files and Todo JSON matched the seed hashes.

- [Corrected GPUI Find at result 2/2](gpui/paired-corrected-gpui-find-second.jpg)

### Attached client placement

The same locked candidate `507D2E342E1BEC494BDFBFB4238E796ED135DF98E7EE9BF312A933DFDF786639` ran explicitly in both frontends, with byte-identical starting fixtures, matching dark settings and 1518 × 969 launcher captures on the same display. Both first Note frames began at (17, 47). The stock editor grew to approximately 1427 × 558 with Details visible. GPUI retained its configured compact 420 × 320 frame. That sizing difference remains open.

In GPUI, pointer drag moved the Note to (117, 97) and the resize handle expanded it to about 581 × 365. Clicking the same Search result raised the existing frame while retaining that position and size. Pop Out exposed the native 422 × 352 child. Dock retired the native child and restored the moved and resized attached rectangle. Opening Quick Notes then left 16 pixels below the resized editor. Opening Quick Notes under the larger stock editor left 17 pixels. Both launchers retired with exit 0 and the Note and Todo fixtures kept their original hashes.

| State | egui | GPUI |
| --- | --- | --- |
| First attached Note | [Capture](egui/placement-egui-first-note.jpg) | [Capture](gpui/placement-gpui-first-note.jpg) |
| Quick Notes opens below the editor | [Capture](egui/placement-egui-stacked.jpg) | [Capture](gpui/placement-gpui-stacked.jpg) |

[GPUI moved and resized after Dock](gpui/placement-gpui-docked.jpg) · [Stock rendered typography, folds, task, callout and bare www text](egui/placement-egui-render-reference.jpg)

### Render typography, folds and task replay

Explicit egui and GPUI used the same locked Windows candidate `E225100B80A223243B7E23CD206E8DC11081CFB89B151FD18176AD05741F69A9`, with identical starting fixtures and dark settings, matched 1518 × 969 launcher captures and an approximately 1427 × 558 Note at (17, 47). Details was hidden in both. GPUI closed the former large heading gaps and matched the stock link colors without the earlier persistent underlines. The `www.example.invalid/second` text is plain in both. The GPUI fold buttons now show full arrow glyphs. Clicking Café first hid its body and the nested section, and expanding restored both. Stock still groups the fold heading rows more tightly and draws a different expanded glyph and task checkbox. Its callout starts about 47 pixels higher than GPUI in this state.

The preview checkbox changed the exact source marker to `[x]` in both frontends. GPUI Ctrl+Z from Split restored the original marker and the preview checkbox. Stock Ctrl+Z after switching from Render to Split left the checkbox selected in this replay, and a second pointer click restored it. The ordinary rendered Todo link still opened the exact task in both frontends. Stock placed the attached Todo below the wide editor, whereas GPUI overlapped the Note. Both isolated processes exited 0 and all three Notes and Todo JSON matched the seed hashes.

| State | egui | GPUI |
| --- | --- | --- |
| Matched Render with Details hidden | [Capture](egui/preview-egui-render-reference.jpg) | [Capture](gpui/preview-gpui-render-corrected.jpg) |
| Checked task and authored marker in Split | [Capture](egui/preview-egui-task-checked-split.jpg) | [Capture](gpui/preview-gpui-task-checked-split.jpg) |

[Stock preview Todo placement](egui/preview-egui-todo-open.jpg)

### Attached Todo below the source Note

The locked `750573E85E23B0BC99FEF1943AFEF46F30D2A060B6F1A5806D62528E03E85267` GPUI replay reused the stock Split capture and its identical fixture. Both had a wide Note at (17, 47) and the exact 360 × 260 Todo frame at (17, 621). The Todo used the stock selected title fill and rules around the fixed filter and footer. A pointer drag changed the priority from 1 to 15. Native Pop Out and Dock retained the draft and Dock returned it to the same position below the Note. Scrolling reached the lower editor controls while the footer stayed in place. Cancel restored Priority 1 and the launcher exited 0. All documents and the Todo store matched their seed hashes.

- [Stock exact attached Todo](egui/preview-egui-todo-open.jpg)
- [GPUI exact attached Todo](gpui/todo-placement-gpui-attached.jpg)

### Stock initial content sizing

A separate fresh stock fixture used the locked `E225100B…` candidate. With the same configured 420 × 320 default and Details visible, Parity Mention with zero aliases opened at approximately 420 × 374 and Parity Peer with one alias at about 708 × 420. The two-alias Parity Anchor, newly opened with Details hidden, used 420 × 320. Showing Details then expanded that same open editor to around 1244 × 558, while a fresh open with Details already visible measured 1427 × 558 in the earlier captures. Hiding Details on the one-alias editor kept its expanded rectangle. The stock profile retired with all fixture data hashes intact. These are content- and lifecycle-dependent sizes.

- [No aliases](egui/size-reference-egui-zero-aliases.jpg)
- [One alias](egui/size-reference-egui-one-alias.jpg)
- [Two aliases with Details hidden at first open](egui/size-reference-egui-two-aliases-details-hidden.jpg)
- [Two aliases after Show Details](egui/size-reference-egui-live-details-open.jpg)

### Literal foldable headings and Find

The stock `750573E8…` and GPUI `66F4F250…` Windows candidates opened identical notes with Details hidden on the same display. Both attached Note frames started at (17, 47). After widening GPUI to the stock Split width, each frame measured about 1243 pixels wide. Stock remained about 320 pixels tall while the GPUI resize clamped at 360. Stock also widened the initial Render frame to fit the long literal heading, so automatic width depends on more than the Details content.

Both previews showed the literal emphasis, wiki syntax and Todo token in the ATX heading, and preserved code ticks and emphasis in the multiline Setext title. Clicking the first fold button hid the exact section. Ctrl+F, typing `needle` and pressing Enter highlighted the second match and its authored Setext source in both. The ordinary body Todo link remained actionable and opened the exact task in GPUI. Both applications exited 0 and all four Markdown files and the Todo JSON matched their seed hashes in both profiles.

| State | egui | GPUI |
| --- | --- | --- |
| Literal ATX and Setext headings in Split | [Capture](egui/literal-heading-egui-split.jpg) | [Capture](gpui/literal-heading-gpui-split.jpg) |
| Folded first section and Find 2/2 | [Capture](egui/literal-heading-egui-find-second.jpg) | [Capture](gpui/literal-heading-gpui-find-second.jpg) |

### Literal task labels and checked destinations

Explicit egui and GPUI on the same locked `50D35CE92B6791841FBA156838183A067653018D5162DE3C7208D0039647FF8F` Windows candidate used byte-identical dark fixtures and matching 1040 × 420 Note frames at (17, 47). Both rendered the literal `**Tâche**`, the wiki alias, the raw Todo token and the authored web label. The ordinary preview line displayed the resolved task title. The stock reference and GPUI both opened exact Parity Peer from the wiki label. On the linked candidate both opened the exact Todo at Priority 1 below the source Note. Split Find `Peer label` showed 1/1 and highlighted the authored alias and task row in both frontends. Both processes exited 0, and the four notes and Todo JSON matched the seed hashes.

GPUI task controls still use closer horizontal spacing and a different checkbox appearance. The Web label was observed and the checked URL policy was tested, with external browser activation still open.

| State | egui | GPUI |
| --- | --- | --- |
| Literal task and ordinary preview in Render | [Capture](egui/literal-task-egui-render.jpg) | [Capture](gpui/literal-task-gpui-render.jpg) |
| Alias Find in Split | [Capture](egui/literal-task-egui-find.jpg) | [Capture](gpui/literal-task-gpui-find.jpg) |

[Exact GPUI task destination](gpui/literal-task-gpui-todo.jpg)

### Selectable callout titles and compact attached resize

Both frontends ran the locked `40185676006FBBBB174E1B9D35E348E8594B3717B0741CFBDAE8A6910D03593D` Windows candidate with the same dark fixture and a 920 × 420 attached frame at (17, 47). Pointer drag selected the literal `**Café title**` in both. Ctrl+F found `Café title` at 1/1 and outlined the whole callout. GPUI resized to 920 × 320 and scrolled the lower card into view.

The GPUI callout Web click opened the fixture in Chrome and the listener recorded the exact request. Two egui clicks across the reference and matched candidates yielded no request or browser window. The stock behavior remains open. GPUI still wraps Show Outline to a second toolbar row at 920 pixels, where egui keeps one row.

| State | egui | GPUI |
| --- | --- | --- |
| Pointer selection of the literal title | [Capture](egui/callout-egui-title-selected.jpg) | [Capture](gpui/callout-gpui-title-selected.jpg) |
| Find 1/1 and callout outline | [Capture](egui/callout-egui-find.jpg) | [Capture](gpui/callout-gpui-find.jpg) |
| 920 × 320 frame after resize and scroll | | [Capture](gpui/callout-gpui-compact-resize.jpg) |

### Note toolbar wrapping and source context menu

Both frontends ran the locked `F1079B724778B04966FAE192976F8C304E4621F45099EC6B992E76DC5FE5D043` Windows candidate with the same dark callout fixture and attached origin (17, 47). Render at 920 × 420 used one toolbar row in both. The controls measured 28 pixels high and the first callout began at y165 in both. Split at 920 pixels wrapped the Outline control in both, and both fit it on the first row at 1040 × 420. GPUI still leaves approximately 15 pixels extra at the end of the toolbar. Pointer activation opened Outline and the Markdown button anchored its menu below the control.

Right-click at the same source position opened the same five ordered commands. The egui menu measured approximately 116 × 180 pixels and GPUI approximately 123 × 156. Escape dismissed the GPUI menu and returned source focus. The background and text metrics also differ in the Split source pane.

| State | egui | GPUI |
| --- | --- | --- |
| Render at 920 × 420 with callout title selected | [Capture](egui/toolbar-egui-callout-render.jpg) | [Capture](gpui/toolbar-gpui-callout-render.jpg) |
| Split at 1040 × 420 with source context menu | [Capture](egui/toolbar-egui-callout-split-menu.jpg) | [Capture](gpui/toolbar-gpui-callout-split-menu.jpg) |

### Split source pane reconciliation

On the locked GPUI candidate `05664A0AD74017954B6DF22708FFFC8547AD61B9EB447A14AB1C616981328BFC`, the 1040 × 420 Split replay reused the same egui reference immediately above. The source now uses the common window surface color, its right edge matches stock at x528, and the divider and preview start within one pixel of stock. The new source line spacing matches the fixture at roughly 23 pixels per line. Remaining differences include glyph shapes, line wrapping, an approximately eight-pixel first-line offset and the menu height. The source context menu now measures approximately 116 pixels wide in both. Right-click, Down, Right and Enter invoked Add Checkbox. Ctrl+Z restored the exact source. Shift+F10 reopened the menu and Escape dismissed it.

[Stock reference](egui/toolbar-egui-callout-split-menu.jpg) · [Updated GPUI source and menu](gpui/split-source-gpui-callout-menu.jpg)

### Attached sizing with Notes Details

The locked GPUI candidate `2C11E336BE8E03F867A3875F21DD62E1C55BDA31814A7132B0443B89ED14D213` reused the same Notes and Todo fixtures, default 420 × 320 size, dark appearance and display as the [stock sizing reference](#stock-initial-content-sizing). Frame measurements are approximate.

| State | egui | GPUI |
| --- | --- | --- |
| Zero aliases with Details visible | [420 × 374](egui/size-reference-egui-zero-aliases.jpg) | [420 × 373](gpui/size-gpui-zero-aliases.jpg) |
| One alias with Details visible | [708 × 420](egui/size-reference-egui-one-alias.jpg) | [717 × 415](gpui/size-gpui-one-alias.jpg) |
| Two aliases with Details hidden on open | [420 × 320](egui/size-reference-egui-two-aliases-details-hidden.jpg) | [420 × 320](gpui/size-gpui-two-aliases-hidden.jpg) |
| Same Note after Show Details | [1244 × 558](egui/size-reference-egui-live-details-open.jpg) | [1445 × 563](gpui/size-gpui-two-aliases-details-open.jpg) |

Both aliased GPUI rows now fit once expanded. The live GPUI width fits the complete row and is close to the 1427-pixel width of stock on a fresh open with Details visible. The stock live transition uses a narrower frame and briefly clips the second alias controls. Matching that transition and automatic width for long headings remain open. Hiding Details on the one-alias Note kept its frame. After manually resizing the two-alias Note to approximately 1019 × 463, toggling Details retained the frame. Actual wheel scrolling reached the bottom of Details independently. Related Notes and Mentions changed the active Backlinks tab. Pop Out and Dock retained the selected Mentions tab, Details scroll and attached size. The native child retired on Dock.

[Manually resized Details](gpui/size-gpui-manual-details-scroll.jpg) · [Retained Details after Dock](gpui/size-gpui-manual-after-dock.jpg)

### Attached width from literal fold headings

The locked GPUI candidate `012D4087A7345ABE968538CB035B25D1F5E183E16663E0BD549A129DBCEF71DA` reused the [stock literal heading fixture and reference](#literal-foldable-headings-and-find). With Details hidden, the Note opened at approximately 622 × 320 in Render and expanded to about 1246 × 320 after clicking Split. The corresponding stock widths were approximately 621 and 1243 pixels. Both literal headings fit on single lines. Clicking the first heading fold removed the matching body and kept the frame. Clicking again restored the fixture view. The actual Split source wraps the long source line differently from egui, and the preview still differs in font and block spacing.

[GPUI Render](gpui/heading-fit-gpui-render.jpg) · [Stock Split](egui/literal-heading-egui-split.jpg) · [GPUI Split](gpui/heading-fit-gpui-split.jpg)

### Note source typeface

The locked GPUI candidate `36FC7F815E8B3152DF9AC036145D4FBAD81DE02687827DB9E87575180DA65070` uses the same bundled Hack font as the stock Note source. The same fixture and roughly 1246 × 320 GPUI Split frame reproduced the stock glyph shape and horizontal advance for the first source line. Wrapping still differs around punctuation. Stock moves the entire Todo token to the second line and GPUI breaks after its final hyphen. The GPUI source also starts lower. Native Ctrl+F found the exact Unicode `Café needle` at 1/1 with source and preview highlights.

[Stock Split reference](egui/literal-heading-egui-split.jpg) · [GPUI Split](gpui/source-hack-gpui-split.jpg) · [GPUI Unicode Find](gpui/source-hack-gpui-find.jpg)

### File links and browser handoff

Both frontends ran locked candidate `21B1E925D269BBF6A8EED4AC6E04E25727BFBE8ECCC8A9B07E34B5B26C0E017F` with byte-identical disposable notes at (17, 47), 920 × 420. The stock preflight folder click and the final GPUI folder click opened the exact fixture directory. The stock preflight reveal opened Documents. On the shared corrected route both frontends selected the exact `Selected note path.txt` in Explorer, including the spaces in the path. Missing-target feedback appeared in the stock error toast and the GPUI Note footer. The launcher snapshots show the layout and show the disposable fixture labels.

A separate stock click on a fresh loopback URL opened a Chrome tab at the loopback address. The first listener stopped on a connection that did not send a request within its read timeout. After restarting the listener with an idle-connection retry, refreshing that same tab produced the exact expected request and unique page title. The fixture tab was closed. This confirms stock browser handoff after the earlier callout attempts yielded no receipt. GPUI's exact browser handoff was verified in the earlier callout replay.

[Stock Note preview](egui/file-link-egui-note.jpg) · [GPUI Note preview](gpui/file-link-gpui-note.jpg)

### Note window surface and vertical alignment

The locked GPUI candidate `3D72480C26CA40BFCC5316E6B7EE9F2D913AEC310B3345FC46D45FDA2D13C572` reused the fixed-theme and DPI callout reference. The Note uses the stock window surface color and the callouts retain their contrasting fill. At 920 × 420 Render the toolbar top matches stock at y98 and the larger title arrow remains actionable. At 1040 × 420 Split, the source border, first line and bottom edge match the stock vertical position, with the same right-click origin. The first callout starts approximately six pixels higher in GPUI. Preview spacing, context menu row height and source wrapping remain open.

Clicking the attached title arrow collapsed the Note to its title. A second click restored the exact frame. Dragging the resize handle widened it by 120 pixels and Split and right-click remained reachable.

[GPUI Render](gpui/chrome-gpui-render.jpg) · [Stock Split](egui/toolbar-egui-callout-split-menu.jpg) · [GPUI Split](gpui/chrome-gpui-split-menu.jpg)

### Source word wrapping across hosts

The locked GPUI candidate `B96C1CB9EBD3A0E4F611ED2FDD5119B196178C2E4CD10FBC30D366C00C778C10` reproduced the stock line break in the matched Split fixture. The authored `@todo:parity-todo` moved as one token to the second visual line. The numeric positions and line spacing of the first source lines closely matched at the approximately 1246 × 320 GPUI frame and 1243 × 320 stock frame. Clicking within the second visual line and typing a Unicode marker edited the corresponding original byte location. Ctrl+Z restored the exact heading and source. Pop Out used the compact native frame. Dock restored the attached Split layout and retired the exact native child. Remaining gaps include preview block spacing and some menu geometry.

[Stock Split](egui/literal-heading-egui-split.jpg) · [GPUI Split](gpui/source-word-wrap-gpui-split.jpg) · [GPUI after Dock](gpui/source-word-wrap-gpui-docked.jpg)

## P0.09 Consolidated Windows reconciliation

The retained Quick Notes and Note Editor were exercised against egui with disposable, byte-matched Notes/Todo fixtures. Each paired capture used the same display and theme and matching client size where the behavior supported it. The screenshots show the 1518 × 969 launcher including its frame. No independent physical DPI reading was made.

| Area | Windows evidence | Remaining acceptance |
| --- | --- | --- |
| Browse and row menus | Same 360 × 240 attached frame, centered title, toolbar, ordinary right-click, Meta, keyboard Manage aliases and filter retained through Pop Out and Dock. Fresh native windows both measured 362 × 272. [Browse replay](../quick-notes/README.md#browse-chrome-row-menu-and-native-geometry) | Menu row heights, title icon size and all optional actions in both hosts |
| Details, Aliases and Backlinks | Compared zero, one and two aliases, selected Backlinks categories, independently scrolled Details and retained a resized frame and tab through Dock. [Details sizing](#attached-sizing-with-notes-details) | Exact stock live width transition for an already open two-alias Note and full cross-mode alias interaction matrix |
| Links | Checked exact related Note and Todo destinations. Both frontends reached Explorer, selected the same file and reported a missing target. Both handed off a controlled URL to Chrome. [File and browser replay](#file-links-and-browser-handoff) [Todo replay](#corrected-find-and-repeated-todo-transfer) | Other external schemes and specialized link variants retain their original scope |
| Source, Render and Split | Compared toolbar wrapping, background, divider, Hack source face and literal word wrapping. Exercised actual keyboard menu navigation, insertion, Undo, Find, heading folding and pointer selection. [Source menu](#split-source-pane-reconciliation) [Word wrapping](#source-word-wrapping-across-hosts) [Callouts](#selectable-callout-titles-and-compact-attached-resize) | Menu row heights, preview block density and advanced editor/child criteria |
| Windowing | Verified ordinary attached placement, retained move and resize, title collapse, compact Pop Out and Dock, exact dirty draft and related Todo transfer. [Placement](#attached-client-placement) [Details transfer](#attached-sizing-with-notes-details) | Remaining native settings, platform and final acceptance scenarios |

The corrections above were verified in grouped locked candidates and selected earlier behavior was rerun under the corrected Windows Nextest runner. The scoped daily-driver comparison is recorded here. Full G12 acceptance remains open under the original goal.

## Paired Save Conflict and Plain Links

The stable `b7bfa29d` launcher with SHA-256 `DA30411DC3500F86B9F06191255EB59FC01F306FA7055B70817EFD09E1BF0314` ran both 1516 × 937 profiles with distinct `ML_NOTES_DIR` fixture directories. Both showed the three conflict choices for `note new alpha` with an unindexed case-variant `alpha.MD`. Cancel preserved the draft and left the original as the only note, at SHA-256 `F564EF0D701DC382FDF65B360B59776F3F78A929F7099058314689723C0A72E7`.

GPUI Save as New kept the original and created `alpha-1.md`, with the candidate SHA-256 `5F311A22F283B8791F7B0740412FEBC7EBC01044F27EEE06BAFF76C356648FFD`. Stock Save as New left only lowercase `alpha.md` with the same candidate bytes, replacing the original. A separate GPUI explicit Overwrite correctly replaced its disposable original and left the candidate at the requested identity. At matched size, GPUI displayed a wider prompt and rendered its title as body text. Stock used a separate title bar.

In separate stock and GPUI sessions starting from the same saved bytes, Plain Links reported one synthetic URL and zero directories, files, protected candidates or skipped paths. Cancel retained the URL, Convert replaced it with `[example](https://example.test/alpha)`, and one Undo restored the plain URL. Discard closed the unsaved draft without changing the saved file SHA-256 in either run. Stock centered the review and used a separate title bar while GPUI placed a wider review near the top of the window. No URL was opened.

- [Stock Note exists](g12-note-conflict-egui-da30411d.jpg)
- [GPUI Note exists](g12-note-conflict-gpui-da30411d.jpg)
- [Stock Convert Plain Links](g12-note-plain-links-egui-da30411d.jpg)
- [GPUI Convert Plain Links](g12-note-plain-links-gpui-da30411d.jpg)

### GPUI Link New and Insert Link native transfers

The same `b7bfa29d` executable used the saved disposable Note and selected `Disposable`. Ctrl+. → Insert link → Link new opened a blank name. Pop Out and Dock preserved `Café fixture`; Link created `cafe-fixture.md` and replaced the exact selection with `[[cafe-fixture]]`. One Undo restored the parent source and kept the created target file.

Markdown → Insert Link prefilled `Disposable` and a blank URL. After entering `https://example.test/insert`, Pop Out retained both values. Insert from the native host wrote `[Disposable](https://example.test/insert)` over the captured selection. One Undo restored the original source, and the parent file retained SHA-256 `5F311A22F283B8791F7B0740412FEBC7EBC01044F27EEE06BAFF76C356648FFD`. The synthetic URL was never opened. Matched stock form presentation and remaining cancellation cases stay open.

### Corrected Save as New and retained Notes policy

The corrected paired stable launcher had SHA-256 `BBFE40A348D0F2F064E3465168EF4BC10FC2BA2F2F5FC4BA8EE8E06258B9E469`. Both modes used fresh case-variant originals. Save as New in each created `alpha-1.md` with SHA-256 `5F311A22F283B8791F7B0740412FEBC7EBC01044F27EEE06BAFF76C356648FFD` and kept `alpha.MD` byte-identical at `F564EF0D701DC382FDF65B360B59776F3F78A929F7099058314689723C0A72E7`.

On the same GPUI launcher, Settings Search reached **Always overwrite existing notes**. Saving the three policies changed only `note_always_overwrite` from false to true, `note_confirm_discard_unsaved_changes` from true to false and `note_save_on_close` from false to true in the disposable profile. The already-open Note then saved a scratch edit to `alpha-1.md` when closed, with no decision prompt. The original `alpha.MD` stayed byte-identical. Both owned launchers exited.

### Matched centered Note prompts

The two frontends used the same stable launcher at SHA-256 `5715ECE1BD1F67FC99905C17ECFA7FE95034C8584E36167BDD47C41604AC9418` and separate 1516 × 937 disposable profiles. At rest, both Note Conflict dialogs measured about 340 × 112 at x588, y427–428. Plain Links measured about 340 × 248 at x588, y359–360 in both modes. GPUI now uses a separate tinted title, left-to-right stock button order and adjacent Plain Links label and count columns. The close icon, primary action emphasis and window shadow still differ slightly.

GPUI title close dismissed the conflict in the attached and native Note. Escape dismissed attached Plain Links. In the 422 × 352 native Note window, Plain Links was centered inside its owning window and its title close returned to the unchanged source. The native Convert action replaced the exact synthetic URL and one Undo restored the plain URL. Stock Cancel kept the source. Both profiles retained only the byte-identical case-variant original and both owned launchers exited.

| Prompt | egui | GPUI |
| --- | --- | --- |
| Note exists | [Stock](g12-centered-conflict-egui-5715ece1.jpg) | [GPUI](g12-centered-conflict-settled-gpui-5715ece1.jpg) |
| Convert plain links | [Stock](g12-centered-plain-links-egui-5715ece1.jpg) | [GPUI attached](g12-centered-plain-links-gpui-5715ece1.jpg) and [GPUI native](g12-centered-plain-links-native-gpui-5715ece1.jpg) |
## MUX link form baseline

On MUX, both frontends ran the same locked fast-dev build of `47b94ab5d064744727787aa8765f07b74336a4f0` at SHA-256 `F4FE2F24A10C278A8823E2B9E3AB20A8862DD5806CDDD93452CFEC5FED96A25E`. Each used a separate disposable working directory, the same dark 1516 × 937 settings, disabled Paste Sequence Next and Cancel shortcuts and a synthetic Note containing “Café link sample.” Both outer launchers measured 1518 × 969.

Stock attached Insert Link and Link New opened directly below the 420 × 320 editor, aligned with its left edge and separated by about 16 pixels. The forms used a centered, tinted title with collapse and close controls, a Pop Out row and 280 × 24 fields. Stock Link New displayed “New note name” and disabled Link with an empty field. GPUI attached Insert Link overlapped the editor and used a left-aligned title, a boxed close control, and approximately 442 × 32 fields. Its native form also stretched the fields across the content.

Stock attached Cancel returned to the editor. One Escape closed its popped-out Insert Link child and left the editor in Edit. Two Escape presses left GPUI's native Insert Link open with the Link text field focused. Its native title Close dismissed the child without closing the launcher. Stock native capture intermittently showed the overlapping launcher, so the native comparison does not establish matched content presentation. Neither fixture's source file changed.

## MUX paired attached link forms

The final locked Windows artifact at SHA-256 `497ED681D1A48B6464D9A25E59047CC34B7930B08EC275C61885C433B9A6F111` opened both forms at about (17, 383) in each frontend, with a 460-pixel width, centered title, 280 × 24 fields, and footer actions. GPUI's frame was approximately four pixels taller. Its title-close mark, input fill, label spacing, and window shadow still differed. [Stock Insert Link](egui/mux-attached-insert-link.jpg), [GPUI Insert Link](gpui/mux-attached-insert-link.jpg), [stock Link New](egui/mux-attached-link-new.jpg), [GPUI Link New](gpui/mux-attached-link-new.jpg)

Both frontends prefilled Café and produced `[Café]()` for an empty URL and `[Café](https://example.test/mux)` for the synthetic URL. One Undo restored the selection after either insertion. The URL was never opened. Stock Link New on the final build matched the preceding GPUI correction's `[[cafe-peer]]` replacement and one Undo. Both target files survived and matched at SHA-256 `02B96914B9C6CF6C8D0A48B4BD08C7889CA61DC809663DDF45DF7C43B4CF9BEF`. Both parent files kept their original bytes. GPUI retained the prefilled text when Dock moved its native Insert Link into the attached form, and the attached Link New title Close restored the source selection. The compact native Note-parent and full native visual comparison stay open.

## Split task and Find baseline

Stock shows the Find selection and checked task. Baseline GPUI clips the editor body and leaves no visible source match. [Replay](../../../VALIDATION_LOG.md#g12-p009-note-editor-split-task-and-find)

- [Stock Find](egui/split-task-find.jpg)
- [Stock checked task](egui/split-task-checked.jpg)
- [GPUI clipped Split](gpui/split-task-clipped.jpg)
- [Corrected GPUI Find](gpui/split-task-find.jpg)
- [Corrected GPUI checked task](gpui/split-task-checked.jpg)
- [Corrected GPUI resized](gpui/split-task-resized.jpg)
