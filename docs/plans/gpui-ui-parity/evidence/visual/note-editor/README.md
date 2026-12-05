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
