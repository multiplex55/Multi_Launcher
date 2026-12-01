# Dashboard Editor visual baseline

GUI ID: `dashboard-editor`. Captured November 29, 2026 on Windows. Both frontends used the same disposable default 3 × 3 layout, dark theme and 1516 × 937 physical-pixel launcher on the same display. The scaling percentage was not independently measured. The executable SHA-256 was `03463E150751F1D1A8C1AB5C0B430FD25C46C89C1F473F07FB0D24CFE18C9C8F`, built from the source changes committed in `2ef400fcb`.

- [egui attached editor](egui/default-attached.jpg) opened through Settings → Edit Settings → Search settings `dashboard` → Customize dashboard search result → Customize Dashboard. The attached frame measures approximately 509 × 420 in the launcher capture. Settings stays open alongside it.
- [GPUI current editor](gpui/default-attached.jpg) opened through the launcher home Customize Dashboard button. The inline editor consumes the lower part of the launcher, approximately 1486 × 532, and compresses the dashboard above it. The disposable profile had no dashboard file, so the visible warning accompanies the last-good default layout.

The stock editor groups dimensions, Preview options, and Add slot, Reload and Save into compact controls above collapsible slot rows. GPUI uses full-width slot and widget buttons and puts Reload and Save below both lists. Bring the ordinary controls and slot editing into a compact retained editor while preserving checked draft operations. The stock Pop Out created a distinct native editor window in this run. Its capture returned underlying launcher pixels, so this record includes the attached comparison only.

## Attached GPUI replay

The corrected candidate SHA-256 `9A3B4158F61AF9F2797BD5104A3A8EFBEBCBCEB0154D73B0EAA1C4108344AAD9` used the same disposable profile and launcher size. The editor opened from Customize Dashboard as a 510 × 420 attached frame over the dashboard, leaving Search and the Timer tile in place. Smaller controls and a fixed footer fit the default size. The replay changed Rows to four, moved and resized the frame, and discarded the retained draft. The launcher regained Search focus and no dashboard file was written.

- [GPUI attached editor after reconciliation](gpui/default-attached-reconciled.jpg)

The stock Preview and slot-control organization, native Pop Out and Dock, and Settings route comparison remain open.

## Draft preview replay

The corrected Windows candidate SHA-256 `B40776F53C729C810CD1DEFFC43C351128CEE6D411C82853F0ABDF3D6E8CFE8F` ran on the same display and launcher dimensions with Windows accessibility active. Customize Dashboard opened a saved four-row, three-column disposable layout with nine slots. Show preview displayed their positions. Rows + added a fifth row to the preview while the dashboard underneath kept its saved grid. Discard closed the editor and the file still held four rows. Dragging slots directly in the preview remains open.

- [GPUI unsaved grid preview](gpui/unsaved-grid-preview.jpg)

## Native Pop Out and Dock replay

On the final Windows candidate SHA-256 `678532077AC6F208E9D75131E58248F2D51A10D97AB633676B8D781F1DD8C1B1`, Customize Dashboard opened the attached editor in the same disposable profile. The 1516 × 937 launcher had a saved 4 × 3 grid. An unsaved 5 × 3 draft transferred to the native 512 × 452 editor. Enabling preview in the native window and clicking Dock returned the same preview and draft to the launcher, with the native window retired. Discard left 4 × 3 saved after clean shutdown.

- [GPUI native editor with unsaved preview](gpui/dirty-native.jpg)

## Dirty Dock from hidden-launcher Settings

On November 30, 2026 the locked Windows artifact at `86de271e1` (SHA-256 `632F54CE3B74213BF6BA0B9FD2B359C71E8A336BF54383E3DEC95467AB565371`, PID 21684) opened a dark 1516 × 937 launcher with the disposable saved 4 × 3 layout and both Paste Sequence shortcuts unset. The same display scale as the earlier GPUI capture was used. The OS scaling percentage was not independently recorded.

Edit Settings opened the remembered native Settings window (HWND 59441494). Window Search switched to the owned Character Map witness with Hide After Run enabled. The original launcher (HWND 47254802) was absent from the visible window list before Settings Search `dashboard` and twice Enter opened the separate native Dashboard Editor (HWND 85000508). The launcher stayed hidden and Settings remained open. Rows + and Show preview produced the unsaved 5 × 3 draft. Dock returned that draft and preview to the original launcher, retired only the Editor HWND, and left the exact Settings HWND available. The returned launcher was foreground. Discard and reopen restored 4 × 3, and orderly shutdown left the layout file byte-identical.

The [docked screenshot](gpui/hidden-settings-dirty-docked.jpg) shows the retained grid preview and fixed footer in the compact attachment. The [stock attached baseline](egui/default-attached.jpg) used the saved default 3 × 3 grid. It remains the layout reference for the compact control groups. Direct preview dragging and unexpected native host loss remain open.
