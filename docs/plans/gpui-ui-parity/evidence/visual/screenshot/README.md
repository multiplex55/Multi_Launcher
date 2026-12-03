# Screenshot Editor stock reference

Windows egui replay used candidate SHA-256 `125FFD6C006D6786A0DBFC6D81D28E18FF2BC9F92F12C3BBEE5A8E8AC6E21246`, a disposable profile, 1516 × 937 launcher bounds at 100% scaling, and both Paste Sequence shortcuts disabled. Screenshot Editor was enabled and auto-save and extra-file output were disabled.

Enter `ss` and activate **Screenshot active window** with the owned launcher in the foreground. The capture shows the owned Search window in the editor. The attached editor presents Save and Copy, Zoom and Text Size, the tool row, color swatches, thickness, Undo and Redo above the canvas. Rectangle is the initial tool. Selecting Redact inserts Solid, Blur and Pixelate controls below the tool row. Closing the editor discarded the capture, produced zero PNG files, and the launcher exited 0. Neither Copy nor the region route was invoked.

[Initial editor](egui/active-window-editor.jpg) · [Redaction controls](egui/redact-tools.jpg)
