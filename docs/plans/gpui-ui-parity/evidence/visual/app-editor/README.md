# App Editor

Dark-mode Windows captures on November 30, 2026 used a 1516 × 937 launcher and the same disposable saved-action catalog. Both Paste Sequence shortcuts were disabled. Open File, Apps, then Edit Apps. The first saved row has a test path, description, and arguments.

- [Stock catalog](egui/saved-apps.jpg) and [stock Edit App](egui/edit-saved-app.jpg), locked executable SHA-256 `EB429D81B60DEF4BD0B429F88F388A8A4AB86E19DE9D3E7621A353B97781695D`.
- [GPUI catalog](gpui/saved-apps.jpg) and [GPUI Edit App](gpui/edit-saved-app.jpg), locked executable SHA-256 `35BB880A31A89611C55C065B3D4C1755327D7E8B28AF18652E455EE58E7772E0`.

Search and New App precede the catalog in both frontends. GPUI now groups New App and Refresh in one compact toolbar, leaving the saved and indexed list independently scrollable. Saved records keep Edit, Repair target and Remove together. GPUI's wider default frame keeps more of the Windows target path visible. Both open a distinct Edit App frame with Label, Description, Path, Browse, arguments, Save and Cancel in that order. GPUI places that frame over the catalog. Stock placed it just below the catalog in this capture.

The locked GPUI build passed in 37.00 seconds. New App opened and canceled. Edit opened the exact saved label and arguments, and Cancel closed the form. At approximately 560 × 414 pixels, the catalog retained Search, New App, Refresh and the exact filtered row actions. The separate Edit App frame resized to approximately 420 × 335. Scrolling exposed Args while Save and Cancel stayed visible. Cancel restored the unchanged catalog filter. The default position of the child frame still differs.

- [Compact filtered catalog](gpui/saved-apps-compact.jpg)
- [Compact Edit App scrolled to Args](gpui/edit-saved-app-compact.jpg)

## Saved App Repair

November 30, 2026, Windows dark mode at a 1516 × 937 physical-pixel launcher and 100% scaling. Both Paste Sequence shortcuts were disabled. File → Apps → Edit Apps → Repair target opened the exact disposable saved app with its original description, arguments and missing path. The stock form was about 340 × 420 below its catalog. GPUI used a 620 × 460 attached form over its catalog and kept Choose file and the confirmation footer visible together at default size.

- [Stock App Repair](egui/repair-saved-app.jpg), source 0e806e52d, executable SHA-256 AD1A00539F8F123F6BCD4AE40571B416BAEFF526402F03BDF84DB06746C91D75.
- [GPUI App Repair](gpui/repair-saved-app.jpg), source in this checkpoint, executable SHA-256 DB696CE4C3808336230EEB82A20780B82700E06A155A3AEDB932B8B136CEC175.

GPUI Cancel closed the Windows file picker and retained the repair form. A second picker selection filled the draft without writing the store. Explicit Confirm repair persisted the selected path and preserved the label, description and arguments. Stock typed confirmation produced byte-identical Actions. The fixture executable was never opened.

## Missing applications Edit and Repair

These seven captures show matched dark Windows profiles at 1052 × 812. Both launchers showed one centered diagnostic row with label and description and a centered Action Sheet. Stock offered Execute, Edit App, Repair target…, Pin Current Query Result, Add to Favorites and Recompute Pinned Results. GPUI originally offered Edit App (Edit). The corrected sheet shows Edit App and Repair target…. The later organization replay below covers Pin, Favorites and Recompute. Execute remains open.

The stock 340 × 420 Edit child appears on the right. GPUI uses a 620 × 460 child over the catalog, with the same field order and a wider path field. Both fronts saved the same fixture target and rescanned automatically. Repair using the exact replacement produced the same Actions bytes. [Replay receipt](../../../VALIDATION_LOG.md#g06-p002-missing-applications-edit-repair-and-rescan)

| View | Stock egui | GPUI |
| --- | --- | --- |
| Action Sheet | [Actions](egui/missing-actions.jpg) | [Before](gpui/missing-actions-before.jpg), [corrected](gpui/missing-actions.jpg) |
| Edit App | [Editor](egui/missing-edit.jpg) | [Editor](gpui/missing-edit.jpg) |
| Repair target | [Repair](egui/missing-repair.jpg) | [Repair](gpui/missing-repair.jpg) |

## Missing applications pin and Favorites

The paired dark 1052 × 812 captures show the centered pinned Action Sheet and attached 340 × 420 Favorites form with Label, Command, Args and plugin picker. GPUI places Favorites at the left and wraps the path. Stock places it at the right. [Windows receipt](../../../VALIDATION_LOG.md#g06-p002-missing-applications-pin-and-favorites)

| View | Stock egui | GPUI |
| --- | --- | --- |
| Pinned Action Sheet | [Pinned](egui/missing-pinned.jpg) | [Pinned](gpui/missing-pinned.jpg) |
| Favorites | [Favorite](egui/missing-favorite.jpg) | [Favorite](gpui/missing-favorite.jpg) |
