# Mouse Gestures visual reference

Captured November 29, 2026 from the same Windows fast-dev executable, SHA-256 `CC269B85070609CBAF3DF65A586F4705EEC09844F7C6EA587A0A6F6B825F5361`. Its application source is recorded at `650abe15e`. Both captures use the same display and scaling, dark theme, and 1516 × 937 physical-pixel launcher bounds. The OS scale percentage was not recorded independently.

Both frontends used separate disposable profiles with the same synthetic configuration and one enabled, empty four-direction gesture named Gesture 1. Both Paste Sequence shortcuts were unset. Search `mg edit` (entered in uppercase for the GPUI capture) opened the attached manager with that row selected.

- [Stock egui reference](egui/manager-attached.jpg)
- [Current GPUI comparison](gpui/manager-attached.jpg)

egui groups compact host and catalog actions above a split view. The left pane keeps Enable, Rename and Delete beside the gesture row. The right pane groups the direction mode, token readouts and recording actions. GPUI uses one tall column, places global preferences above the catalog, and moves selected-row actions and editing controls below it. Its row selection takes an extra click on this fixture. The two interfaces also differ in initial attached placement. Preserve GPUI's fixed Search and independent workspace mounting while reconciling the catalog and detail grouping. Port the missing recorder, delete and child-binding workflows through their respective owners. These captures document the starting layout.

The [reconciled GPUI capture](gpui/manager-attached-reconciled.jpg) uses a matching 1516 × 937 window and selected synthetic row. The locked fast-dev build took 30.00 s, SHA-256 `49D3BE7D220E8EFE79A0D11DD22525791E9DDB92A8913BD52E63D2B67E0E1C8E`. PID 23280 exited 0. Add and Reload now form a compact toolbar. The selected row, Rename and Enable are visible in the left catalog and the editable fields appear beside them. The floating frame remains below fixed Search. Stock recorder controls, Bind action, Delete, and the placement and native window gaps identified above remain open. This capture covers the ordinary attached layout at the reference size.

On November 29, 2026, GPUI candidate SHA-256 `C6FBA407FE6BFEAF74DEE1A9CC9D58966B6907F3CCF4033682448515915F8237` recorded a synthetic gesture in the 1516 × 937 dark launcher opened with Search `MG EDIT`. Both Paste Sequence shortcuts were unset. PID 15500 saved a rightward stroke crossing the attached canvas edge, then saved an upward stroke in the 722 × 452 native popup opened from the collapsed attachment. Dock restored the attached selection and saved preview. The display scale was not independently recorded. The captures show that the canvas occupies most of the default-height detail pane, leaving manual Directions below the fold.

- [Native recorded stroke](gpui/manager-native-recorded.jpg)
- [Recorded stroke after Dock](gpui/manager-docked-recorded.jpg)

The compact recorder build used SHA-256 `EB429D81B60DEF4BD0B429F88F388A8A4AB86E19DE9D3E7621A353B97781695D`. The attached manager had its default size in the same 1516 × 937 launcher. A rightward stroke saved `R` and its preview. Save directions and Bind Set Query were reachable without resizing or scrolling. Bind Set Query opened the exact row's child dialog, which saved the disposable `calc 2+2` binding. This exercises the editor canvas and authoring. Global gesture dispatch remains unverified.

- [Compact recorder and binding area](gpui/manager-compact-recorder.jpg)

The [compact binding scroll capture](gpui/compact-binding-scroll.jpg) shows the default 720 × 420 attached frame in the dark 1516 × 937 launcher. The locked artifact built over `bed1f0745` in 23.81 seconds, SHA-256 `E746C6ABD51643B0ABF05029C67F13BF6245D15A276B5A9B4F9B7C6276C669FD`. From `mg edit`, wheel scrolling the synthetic Set Query gesture reached Remove binding and Save Set Query while the title bar stayed fixed. Remove binding opened the exact review, and Cancel dismissed it without a resize.

On the same artifact, Pop Out retained the selected synthetic binding in the native Mouse Gestures window. Wheel scrolling reached Remove binding, which reviewed the same binding name. After Cancel, scrolling back to the top reached Dock. Dock retired the native HWND and the attached editor still showed the exact same binding name. The fixture still contained the selected binding after the replay.

The [stock Bind Action reference](egui/bind-query-and-show.jpg) was captured from the locked Windows artifact at `1103fc553` (SHA-256 `609F6CDACA8578A32ED277E51C09A21B504381AE7A1BD94CB743CE1C3E1FFF0F`). The dark 1516 × 937 launcher used `mg add` with one disabled synthetic gesture, two saved bindings and both Paste Sequence shortcuts disabled. The attached child shows the Label field, inline Type choices with Set query + show selected, Query and Enabled, then the query picker and footer Save and Cancel. The capture was taken before entering a draft. Cancel closed the child.

The [GPUI Bind Action capture](gpui/bind-query-and-show.jpg) used the locked `41632e94d` artifact (SHA-256 `4646E1AE8BAC437F94EAB4BDCAD9EB0E0B271AF9EE06369E072F5D4444FA07B2`, build 7m 18s) on the same dark 1516 × 937 Windows root. From `mg add`, Cancel on a populated Show launcher draft preserved the exact database hash. Save on a fresh draft appended one enabled `set_query_and_show` entry with exact leading and trailing query spaces. Both existing entries and the parent gesture's disabled state were preserved. The current GPUI dialog is a compact alert. Its Show launcher selection lacks a visible mark in the capture, and the stock action-type group, query picker and separate child presentation remain open.
