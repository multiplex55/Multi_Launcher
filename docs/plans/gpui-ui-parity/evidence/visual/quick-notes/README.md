# Quick Notes visual evidence

The November 29, 2026 Windows captures used the dark theme, a 1516 × 937 physical-pixel launcher and an approximately 360 × 240 attached frame. Both Paste Sequence shortcuts were disabled. The owned note directory contained one synthetic Markdown note named `synthetic-quick-note.md`.

In Launcher Search, enter `note`, select **edit notes**, and open **Add Note**. The draft used two synthetic lines and was left unsaved. The stock executable was SHA-256 `FD7E264718A88F1039B33354A2420C47E9B33970949B229D97C4BDDB6EA3D8F1` from the Snippets diagnostic candidate. The corrected GPUI executable built over `74bf9a26c` was SHA-256 `2C5AC0C4C76D4394B52F5AB0F6502611F0C6BBADB1C24AD70BFB7DEA84ACF55B`.

- [Stock browse](egui/browse.jpg) and [stock draft](egui/add-draft.jpg)
- [GPUI browse](gpui/browse.jpg) and [GPUI draft](gpui/add-draft.jpg)

Stock groups browse actions before Search and uses a compact row with title, slug and preview. GPUI puts Add next to Filter and uses full-width row controls. The matched GPUI replay opened the panel, edited the inline draft and returned to Browse on Cancel. The toolbar, row density and native window round trip remain open.
