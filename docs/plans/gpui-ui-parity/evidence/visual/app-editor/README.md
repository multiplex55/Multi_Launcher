# App Editor

Dark-mode Windows captures on November 30, 2026 used a 1516 × 937 launcher and the same disposable saved-action catalog. Both Paste Sequence shortcuts were disabled. Open File, Apps, then Edit Apps. The first saved row has a test path, description, and arguments.

- [Stock catalog](egui/saved-apps.jpg) and [stock Edit App](egui/edit-saved-app.jpg), locked executable SHA-256 `EB429D81B60DEF4BD0B429F88F388A8A4AB86E19DE9D3E7621A353B97781695D`.
- [GPUI catalog](gpui/saved-apps.jpg) and [GPUI Edit App](gpui/edit-saved-app.jpg), locked executable SHA-256 `35BB880A31A89611C55C065B3D4C1755327D7E8B28AF18652E455EE58E7772E0`.

Search and New App precede the catalog in both frontends. GPUI now groups New App and Refresh in one compact toolbar, leaving the saved and indexed list independently scrollable. Saved records keep Edit, Repair target and Remove together. GPUI's wider default frame keeps more of the Windows target path visible. Both open a distinct Edit App frame with Label, Description, Path, Browse, arguments, Save and Cancel in that order. GPUI places that frame over the catalog. Stock placed it just below the catalog in this capture.

The locked GPUI build passed in 37.00 seconds. New App opened and canceled. Edit opened the exact saved label and arguments, and Cancel closed the form. At approximately 560 × 414 pixels, the catalog retained Search, New App, Refresh and the exact filtered row actions. The separate Edit App frame resized to approximately 420 × 335. Scrolling exposed Args while Save and Cancel stayed visible. Cancel restored the unchanged catalog filter. The default position of the child frame still differs.

- [Compact filtered catalog](gpui/saved-apps-compact.jpg)
- [Compact Edit App scrolled to Args](gpui/edit-saved-app-compact.jpg)
