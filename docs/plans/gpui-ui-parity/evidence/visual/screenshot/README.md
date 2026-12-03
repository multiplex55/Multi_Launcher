# Screenshot Editor stock reference

Windows egui replay used candidate SHA-256 `125FFD6C006D6786A0DBFC6D81D28E18FF2BC9F92F12C3BBEE5A8E8AC6E21246`, a disposable profile, 1516 × 937 launcher bounds at 100% scaling, and both Paste Sequence shortcuts disabled. Screenshot Editor was enabled and auto-save and extra-file output were disabled.

Enter `ss` and activate **Screenshot active window** with the owned launcher in the foreground. The capture shows the owned Search window in the editor. The attached editor presents Save and Copy, Zoom and Text Size, the tool row, color swatches, thickness, Undo and Redo above the canvas. Rectangle is the initial tool. Selecting Redact inserts Solid, Blur and Pixelate controls below the tool row. Closing the editor discarded the capture, produced zero PNG files, and the launcher exited 0. Neither Copy nor the region route was invoked.

[Initial editor](egui/active-window-editor.jpg) · [Redaction controls](egui/redact-tools.jpg)

## GPUI active-window preview

Candidate SHA-256 `6D4F8F7C3EDD833E385916B09764D5E53153CA417A28154402E1FC9272E53F2F` used the same visible launcher bounds and output settings. Search `ss` offered the active-window editor entry. The protected route refused capture while the controller's two full-display cursor overlay windows were above the fixture. After raising only the disposable launcher above those windows and invoking the exact Search result through UI Automation, the attached frame displayed the owned launcher at the source's 1530 × 944 capture dimensions. That source includes the earlier refusal message. Close retired the frame, the fixture emitted zero PNG files, and the launcher exited 0.

[Retained preview](gpui/active-window-preview.jpg)

## GPUI basic markup

Candidate SHA-256 `442434BA2402A33986E80674AE4709905E6BA9CD8754A1E837E42948ED5079E1` used the same profile. The covered attempt reported a foreign window obstruction. After raising only the fixture, the owned capture opened with Rectangle and thickness 4. A canvas drag rendered the red outline, Ctrl+Z removed it, and Ctrl+Y restored it. Arrow and Pen added visible strokes in the same editor. Close retired the frame, produced zero PNGs, and the launcher exited 0.

[Rectangle](gpui/markup-rectangle.jpg) · [Undo](gpui/markup-undo.jpg) · [Redo](gpui/markup-redo.jpg) · [Three tools](gpui/markup-three-tools.jpg)
