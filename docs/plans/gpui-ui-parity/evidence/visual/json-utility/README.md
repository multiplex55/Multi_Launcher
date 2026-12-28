# JSON Utility visual evidence

## Stock floating window and essential JSON workflow

An explicit egui launch used executable SHA-256 `7B63F2F942B6A992FC55E3E3F22AA3363AD97C30CCFAD4687C949BAEF89279C6` with an owned 1516 × 937 launcher at 100% scaling. The passive saved JSON Utility pin opened a blank 700 × 480 attached window with its own title, close control, Pop Out and resize grip. Both Paste Sequences shortcuts were disabled before startup. [Attached default](egui/floating-default.jpg)

Format expanded the synthetic source `{"fixture":["β",2]}`. Tree search for `β` reported one match and selected the exact JSON Pointer `/fixture/0`. Minify and Text restored the exact compact source. [Formatted source](egui/formatted-source.jpg) · [Tree pointer](egui/tree-pointer.jpg) · [Minified source](egui/minified-source.jpg)

Pop Out opened the owned native JSON Utility window with the same source. Dock restored the same source in the attached frame. The disposable process exited 0. The replay did not request clipboard access. [Native](egui/native-retained-source.jpg) · [Docked](egui/docked-retained-source.jpg)

## GPUI inline baseline

Artifact `61A99EC8FCDE92D6750CF939F6CA8EA7B9C0EFE3F9692B7A5C532B02405E89A9` opened the passive saved pin below the Dashboard in the root scroll. Search retained startup focus and the editor was blank. The utility had no attached title or resize grip of its own. [Inline baseline](gpui/inline-baseline.jpg)

Selecting the last four characters of `{"fixture":["β",2]}` and using Pop Out kept the source but lost its selection. Direct typing prepended `,3]}` at the start of the native input. Dock retained that edited source, and the disposable fixture retired without clipboard use.

## GPUI floating window and retained editor

The matched attached fixture used artifact `D6463FE4BF66E3D51BA06FB8A91F337B2CE99AB2C84F73660A500037967D07AC`. The saved pin created a blank 700 × 480 floating frame while Search kept startup focus. Format showed the exact structured source, Tree search for `β` selected `/fixture/0`, and Minify restored the exact compact text. The frame moved and resized independently as Search results replaced the Dashboard and clearing Search brought it back. The source remained intact. [Default](gpui/floating-default.jpg) · [Format](gpui/formatted-source.jpg) · [Tree](gpui/tree-pointer.jpg) · [Minify](gpui/minified-source.jpg) · [Moved frame](gpui/floating-moved-search.jpg) · [Resized over Search](gpui/floating-resized-search.jpg)

The final artifact `97135C6334949FBD990BEF29D1C7A0B616AAF48262656474BBB8EDC70AC9C4A3` opened the native JSON window at the stock 702 × 512 outer bounds at 100% scaling. In Text mode, typing immediately after each native host change replaced the exact selected suffix and Undo restored the original bytes. In Tree mode, replacing selected `β` with `2` moved the active pointer to `/fixture/1`; Undo restored `/fixture/0` in both hosts. The stock and GPUI fixtures exited 0. Clipboard effects were left for isolated replay. [Native Text](gpui/native-retained-source.jpg) · [Native Tree](gpui/native-tree-retained.jpg) · [Docked Text](gpui/docked-retained-source.jpg) · [Docked Tree](gpui/docked-tree-retained.jpg)

The stock native Text editor fills the window. The GPUI native Text editor can remain short at its default window size, and compact Tree details require scrolling. Keep those visual refinements with the remaining G14 acceptance work.


## Native Text viewport

The same locked Windows launcher (SHA-256 `FD74B7ABAD65E858586586FCE7EE6FB80E86972C03249E3CEC26053B30CFAA31`) opened the passive JSON pin at 702 × 512 and at matched 506 × 393 visible compact bounds. GPUI Text now reaches the bottom of the native window for short and long documents. Both modes revealed `omega-final` in the long document. In the compact stock run wheel scrolling reached the ending. GPUI Ctrl+End reached it. Shift+Space showed the GPUI Source A badge at the filled editor edge and the Format B badge above it. Selecting A preserved the source. GPUI preserved an exact eight-character suffix across each host transfer. Direct typing replaced `omega` with `delta`, and Undo restored the original. Stock preserved the source across transfers and required a new editor focus for typing in this replay. The modes still differ in toolbar spacing and source typography. All disposable launchers retired.

[Stock short](egui/native-viewport-short.jpg) · [GPUI short](gpui/native-viewport-short.jpg) · [Stock long](egui/native-viewport-long.jpg) · [GPUI long](gpui/native-viewport-long.jpg) · [Stock compact](egui/native-viewport-compact.jpg) · [GPUI compact](gpui/native-viewport-compact.jpg) · [GPUI compact Jump](gpui/native-viewport-compact-jump.jpg)

## Passive pin Jump stock baseline

Stock captures show focus-only hints, separate activation, retained source through Pop Out and Dock, and Clear with Undo. [Replay](../../../VALIDATION_LOG.md#g14-p110-json-utility-passive-pin-jump-stock-baseline)

[initial](egui/jump-initial.jpg), [hints](egui/jump-hints.jpg), [focus](egui/jump-focus.jpg), [min](egui/jump-min.jpg), [format](egui/jump-format.jpg), [tree](egui/jump-tree.jpg), [treehints](egui/jump-treehints.jpg), [text](egui/jump-text.jpg), [pop](egui/jump-pop.jpg), [native](egui/jump-native.jpg), [nfocus](egui/jump-nfocus.jpg), [nmin](egui/jump-nmin.jpg), [dockfocus](egui/jump-dockfocus.jpg), [dock](egui/jump-dock.jpg), [clear](egui/jump-clear.jpg), [undo](egui/jump-undo.jpg)

### Stock Tree Jump and search

[start](egui/tree-jump-start.jpg), [select](egui/tree-jump-select.jpg), [expand](egui/tree-jump-expand.jpg), [search](egui/tree-jump-search.jpg), [next](egui/tree-jump-next.jpg), [prev](egui/tree-jump-prev.jpg), [values](egui/tree-jump-values.jpg), [clear](egui/tree-jump-clear.jpg)

### GPUI toolbar, Undo and Tree Jump

Toolbar and history: [initial](gpui/jump-initial.jpg), [hints](gpui/jump-hints.jpg), [focus](gpui/jump-focus.jpg), [min](gpui/jump-min.jpg), [format](gpui/jump-format.jpg), [tree](gpui/jump-tree.jpg), [treehints](gpui/jump-treehints.jpg), [text](gpui/jump-text.jpg), [pop](gpui/jump-pop.jpg), [native](gpui/jump-native.jpg), [nfocus](gpui/jump-nfocus.jpg), [nmin](gpui/jump-nmin.jpg), [dockfocus](gpui/jump-dockfocus.jpg), [dock](gpui/jump-dock.jpg), [clear](gpui/jump-clear.jpg), [undo](gpui/jump-undo.jpg), [undo2](gpui/jump-undo2.jpg), [undo3](gpui/jump-undo3.jpg), [undo4](gpui/jump-undo4.jpg), [redo](gpui/jump-redo.jpg)

Tree: [start](gpui/tree-jump-start.jpg), [select](gpui/tree-jump-select.jpg), [expand](gpui/tree-jump-expand.jpg), [search](gpui/tree-jump-search.jpg), [next](gpui/tree-jump-next.jpg), [prev](gpui/tree-jump-prev.jpg), [values](gpui/tree-jump-values.jpg), [clear](gpui/tree-jump-clear.jpg), [compact](gpui/tree-jump-compact.jpg)

## Jump label clearance and Tree scroll

Stock [start](egui/badge-stock-start.jpg), [scroll](egui/badge-stock-end.jpg), [selection](egui/badge-stock-pick.jpg). Initial GPUI [start](gpui/badge-before-start.jpg), [no hints after scroll](gpui/badge-before-end.jpg).

Corrected GPUI: [start](gpui/badge-start.jpg), [end](gpui/badge-end.jpg), [pick](gpui/badge-pick.jpg), [idle](gpui/badge-idle.jpg), [search](gpui/badge-search.jpg), [prefix](gpui/badge-prefix.jpg), [chosen](gpui/badge-chosen.jpg), [compact](gpui/badge-compact.jpg), [native](gpui/badge-native.jpg), [beta](gpui/badge-beta.jpg)

[Replay](../../../VALIDATION_LOG.md#g14-json-and-xml-jump-label-visibility)

## Attached grip Jump

GPUI [before](gpui/grip-jump-before.jpg), [keyboard before](gpui/grip-jump-keybefore.jpg), [after](gpui/grip-jump-after.jpg), [keyboard after](gpui/grip-jump-keyafter.jpg), [selected](gpui/grip-jump-selected.jpg), [native](gpui/grip-jump-native.jpg). [Replay](../../../VALIDATION_LOG.md#g14-attached-json-and-xml-grip-jump)

## Passive Unicode repair stock baseline

Stock captures show escaped JSON pointers for a Unicode match, rejected transforms on malformed input, and the repaired match retained through Pop Out. [Replay](../../../VALIDATION_LOG.md#g14-p110-json-passive-unicode-repair-stock-baseline)

[initial](egui/repair-initial.jpg), [match](egui/repair-match.jpg), [bad](egui/repair-bad.jpg), [rejectformat](egui/repair-rejectformat.jpg), [rejectminify](egui/repair-rejectminify.jpg), [rejecttree](egui/repair-rejecttree.jpg), [repair](egui/repair-repair.jpg), [repairedtree](egui/repair-repairedtree.jpg), [format](egui/repair-format.jpg), [minify](egui/repair-minify.jpg), [native](egui/repair-native.jpg)

### First GPUI Unicode repair replay

[initial](gpui/repair-initial.jpg), [match](gpui/repair-match.jpg), [bad](gpui/repair-bad.jpg), [rejectformat](gpui/repair-rejectformat.jpg), [rejectminify](gpui/repair-rejectminify.jpg), [emptybody](gpui/repair-emptybody.jpg), [repair](gpui/repair-repair.jpg), [format](gpui/repair-format.jpg), [minify](gpui/repair-minify.jpg)

### Corrected unavailable JSON Tree state

[rejecttree](gpui/repair-rejecttree.jpg), [disabled](gpui/repair-disabled.jpg), [repairedtree](gpui/repair-repairedtree.jpg), [native](gpui/repair-native.jpg), [clear](gpui/repair-clear.jpg)
