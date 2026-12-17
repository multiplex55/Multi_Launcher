# Quick Notes visual evidence

The November 29, 2026 Windows captures used the dark theme, a 1516 × 937 physical-pixel launcher and an approximately 360 × 240 attached frame. Both Paste Sequence shortcuts were disabled. The owned note directory contained one synthetic Markdown note named `synthetic-quick-note.md`.

In Launcher Search, enter `note`, select **edit notes**, and open **Add Note**. The draft used two synthetic lines and was left unsaved. The stock executable was SHA-256 `FD7E264718A88F1039B33354A2420C47E9B33970949B229D97C4BDDB6EA3D8F1` from the Snippets diagnostic candidate. The corrected GPUI executable built over `74bf9a26c` was SHA-256 `2C5AC0C4C76D4394B52F5AB0F6502611F0C6BBADB1C24AD70BFB7DEA84ACF55B`.

- [Stock browse](egui/browse.jpg) and [stock draft](egui/add-draft.jpg)
- [GPUI browse](gpui/browse.jpg) and [GPUI draft](gpui/add-draft.jpg)

Stock groups browse actions before Search and uses a compact row with title, slug and preview. GPUI puts Add next to Filter and uses full-width row controls. The matched GPUI replay opened the panel, edited the inline draft and returned to Browse on Cancel. The toolbar, row density and native window round trip remain open.

The grouped browse candidate built over `1eaedb3b2` used SHA-256 `2F86ED522A409E317045A1490CA3C5E8431E554A37944FB222FCAE76DCB500F5`. Add Note sits above Search. The note title and Open share a row, followed by the slug and bounded preview. At the same default dimensions, filtering by the synthetic body word `needle` retained the exact note. Activating Open then reproduced a main-thread stack overflow in the downstream Note Editor route. That route and native Quick Notes transitions remain open.

- [Grouped GPUI Quick Notes browse](gpui/browse-grouped.jpg)

Windows GPUI executable SHA-256 `38C09DB23A042CB35CF72B156FF4FDB82422162A05019C9905400ABF526E11A8` opened a two-line unsaved Quick Notes draft. Pop Out moved it to a native Quick Notes window. Dock returned both lines to the attached frame and retired the native window. A subsequent keystroke reached the docked draft without clicking its text area. Cancel returned to Browse and the synthetic note directory still contained only the original fixture. Exact caret and edit history were outside this replay.

- [Dirty Quick Notes draft in the native window](gpui/dirty-draft-popout.jpg)

## Stock Browse menu with Details fixture

The December 4, 2026 stock candidate `6ACED752…` used the dark, fixed-position Details comparison profile and the synthetic Cedar Alias row for `parity-anchor`. The launcher capture measured 1518 × 969 including its outer frame. Both Paste Sequence shortcuts were disabled. From Search `note` → **edit notes**, right-click on the Cedar Alias heading exposed the complete row menu, including Manage aliases, Create note from template, Meta, and the synthetic Todo row. Manage aliases opened the exact Parity Anchor editor while Quick Notes remained visible. [Stock row menu](egui/details-fixture-row-menu.jpg) · [Stock editor Details](../note-editor/README.md#stock-details-with-aliases-and-backlinks)

## Paired Browse and row menu on the alias checkpoint

The locked dual-frontend candidate from `e02a8d069` has SHA-256 `70ADFF130FEA88ADB1EAD88B2703E0429B784AA3E04A6309B6805C355224E107`. Sequential explicit egui and GPUI launches used byte-identical disposable Notes profiles and the same dark theme, physical display, fixed origin and requested 1516 × 937 launcher. Screenshot capture included the outer window at 1518 × 969 for both launches. Independent DPI measurement remains pending. Both Quick Notes frames measured about 360 × 240. Both Paste Sequence shortcuts were disabled.

Search `note` → **edit notes** opened Browse. Right-click on Cedar Alias opened each menu with the same action order and applicable Alias, template, Meta, Remove and Todo items. GPUI Escape dismissed its menu and returned focus to Search. Stock showed the first preview line below wrapped metadata at the same compact size where GPUI showed only title and metadata. Stock centered the window title and positioned Browse near the top left, while GPUI placed it lower and left-aligned the title. Menu row height and separators differ. These presentation criteria remain open.

- [Paired egui Browse](egui/paired-details-fixture-browse.jpg) and [row menu](egui/paired-details-fixture-row-menu.jpg)
- [Paired GPUI Browse](gpui/paired-details-fixture-browse.jpg) and [row menu](gpui/paired-details-fixture-row-menu.jpg)

On this candidate, GPUI Manage aliases terminated during first paint of the two-alias editor because two sibling Alias labels shared an accessibility ID. See the [Note Editor diagnosis](../note-editor/README.md#paired-candidate-details-crash-and-stock-todo-destination).

### Corrected compact Browse

The grouped Windows correction candidate SHA-256 `8D4D28723EFC124902D9BA2218DDDF3EE3B4AA029DBB7C6A7F5BF611DD2C7747` used a fresh copy of the untouched fixture. At the same 360 × 240 frame size, Cedar Alias showed its preview below the metadata, matching the stock presence and order. Tab moved from Search to the Cedar Alias row. Shift+F10 opened the current row menu and Manage aliases opened the exact retained Note Editor. No pristine fixture bytes changed. Menu line height, title alignment and initial placement remain open. [Corrected Browse](gpui/paired-details-fixture-browse-corrected.jpg)

## Browse chrome, row menu and native geometry

Explicit egui and GPUI used locked `EF4B55015F3C366DD2ACF8FEBDF5E575E907F9662156E91C3AF840875735B28F` with byte-identical Notes settings, the dark theme, the same display and a 360 × 240 attached frame at (17, 47). GPUI now centers the 42-pixel title bar, uses the window surface color, and positions the toolbar at the stock y98. Both show Cedar Alias, metadata and preview in that order. GPUI still has a stronger Search focus ring, a smaller title close glyph and denser menu rows. Right-click at (63, 222) showed the same actions and Meta opened Wrap links in note in both. The stock menu is approximately 40 pixels taller and its nested keyboard dismissal differs. GPUI also opened Manage aliases on the exact attached editor from the keyboard menu while Browse remained open.

Both retained the Cedar filter through native Pop Out and Dock. Stock first opened at 362 × 272. GPUI initially opened at 1906 × 1052 because its hidden native host had no saved size and did not run the default geometry fallback. The locked correction `37D939CB193EA95A5FD6DAA5F48BE0151278E0A1C08DC76088806ADBEAF0813C` opened at 362 × 272 with the same filter. The Windows Size system menu resized the GPUI native window to 406 × 294. Dock restored the independent 360 × 240 attached frame, and a second Pop Out restored 406 × 294. Dock retired the native child and the title close returned focus to launcher Search.

| State | egui | GPUI |
| --- | --- | --- |
| Attached Browse | [Capture](egui/browse-chrome-egui.jpg) | [Capture](gpui/browse-chrome-gpui.jpg) |
| Row context menu | [Capture](egui/browse-chrome-egui-menu.jpg) | [Capture](gpui/browse-chrome-gpui-menu.jpg) |
| Meta submenu | [Capture](egui/browse-chrome-egui-meta.jpg) | [Capture](gpui/browse-chrome-gpui-meta.jpg) |
| Initial native Browse | [362 × 272](egui/browse-chrome-egui-native.jpg) | [362 × 272](gpui/browse-chrome-gpui-native.jpg) |

[GPUI native size restored after a second Pop Out](gpui/browse-chrome-gpui-native-resized.jpg)
