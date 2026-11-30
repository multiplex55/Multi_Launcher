# Execute from the Folder action sheet

GUI ID `universal-action-sheet`. November 30, 2026 Windows captures used the dark theme, 100% scaling, a 1516 × 937 physical-pixel launcher and both Paste Sequence shortcuts disabled. Select the synthetic Folder row and press Ctrl+Enter. Both fixtures resolve to the same existing disposable directory. The GPUI fixture uses its alias from the earlier authoring replay.

- [Stock action sheet](egui/folder-execute.jpg), source `b79607c59`, executable SHA-256 `38E5B5A81B7EA2B35926AADB89D91BA3CA77BF60D0F42861EE3223AA73D321AB`.
- [Corrected GPUI action sheet](gpui/folder-execute.jpg), source in this checkpoint, executable SHA-256 `04A5801080AE8E532AACE609CF72FE0272762829661E6919F81EBCCAE014DE37`.

Execute appears first again, above Set Alias, Repair target and Remove Folder. GPUI uses the standard top-positioned Kit dialog. Stock uses a centered sheet with grouped rows, includes the selected result in its title and exposes additional pin operations.

Windows replay selected the GPUI Execute button, observed the exact newly opened Explorer directory and verified one history entry for that path, query and click. A separate Bookmark action sheet showed Execute above Set Alias and Remove Bookmark. Escape dismissed it before opening the URL.

The [grouped GPUI action sheet](gpui/folder-grouped.jpg) uses the exact stock label and fixture at the same 1516 × 937 geometry. Its locked executable SHA-256 is `A2129B705C32D8C50311C9DEBDE6A8CB5AFC9FF6F9D108B187B8476CC5DF6EE0` and its source is in this layout checkpoint. Both sheets now center the dialog, identify the selected result in the title and group left-aligned rows with separators. The GPUI dialog keeps its explicit Close footer and short action labels.

Typing Alias filtered to Set Alias, and Enter opened the exact prefilled attached draft. Cancel preserved the folder file byte for byte. The sheet Close button dismissed the dialog and restored focus to the original Search query.
