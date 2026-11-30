# Mouse Gesture Settings visual reference

Stock egui on Windows, November 29, 2026. The launcher measured 1516 × 937 physical pixels in the dark theme. The attached settings frame measured approximately 520 × 480. Display scale was not recorded independently. The executable SHA-256 was `8FC8F568C35F3E04871E6CC067ACC67F1C62D37FEBB83D4ED0C3B8D67550B265`. The copied executable predates the GPUI recorder canvas.

Opened through Search `mg settings` on a disposable profile with one empty gesture, no ignored titles and both Paste Sequence shortcuts unset. The body scrolls independently of the Reload, Save, Close and Pop Out footer. The screenshots show the initial clean state and the lower sections after dragging the scrollbar.

- [Stock settings top](egui/settings-attached.jpg)
- [Stock settings lower sections](egui/settings-attached-lower.jpg)

The GPUI candidate SHA-256 `79B2BF949511B58A68D1AC1B1B466F2D40D651B7EDBB403EFEDABCE1949E7B8D` used the same 1516 × 937 launcher size and dark theme, with Windows accessibility active. Search `MG SETTINGS` opened the attached form. The checkbox was visibly checked after Save and after native Reload from an unsaved change. The native popup was 522 × 512 including frame chrome. Dock restored the 520 × 480 attached form. The launcher keeps Search above the workspace, so the attached frame starts lower than in egui.

- [GPUI attached after Dock](gpui/settings-docked.jpg)
- [GPUI native after Reload](gpui/settings-native-reloaded.jpg)

The common Settings shortcut, lower-section comparison and visibility and focus edge cases remain open.
