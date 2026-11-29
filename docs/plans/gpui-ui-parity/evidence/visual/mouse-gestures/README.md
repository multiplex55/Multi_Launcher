# Mouse Gestures visual reference

Captured November 29, 2026 from the same Windows fast-dev executable, SHA-256 `CC269B85070609CBAF3DF65A586F4705EEC09844F7C6EA587A0A6F6B825F5361`. Its application source is recorded at `650abe15e`. Both captures use the same display and scaling, dark theme, and 1516 × 937 physical-pixel launcher bounds. The OS scale percentage was not recorded independently.

Both frontends used separate disposable profiles with the same synthetic configuration and one enabled, empty four-direction gesture named Gesture 1. Both Paste Sequence shortcuts were unset. Search `mg edit` (entered in uppercase for the GPUI capture) opened the attached manager with that row selected.

- [Stock egui reference](egui/manager-attached.jpg)
- [Current GPUI comparison](gpui/manager-attached.jpg)

egui groups compact host and catalog actions above a split view. The left pane keeps Enable, Rename and Delete beside the gesture row. The right pane groups the direction mode, token readouts and recording actions. GPUI uses one tall column, places global preferences above the catalog, and moves selected-row actions and editing controls below it. Its row selection takes an extra click on this fixture. The two interfaces also differ in initial attached placement. Preserve GPUI's fixed Search and independent workspace mounting while reconciling the catalog and detail grouping. Port the missing recorder, delete and child-binding workflows through their respective owners. These captures document the starting layout.
