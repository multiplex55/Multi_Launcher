# Diagram Studio and Mermaid Viewer evidence

## Stock source, preview, and dirty close

December 13, 2026, explicit egui on stable launcher SHA-256 `FD2F26902959DBB1D4EFA76BF3C25050CE073E48866D2017F05B7DDC43FA85F9`. The Computer Use application was `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. The 1516 × 937 dark launcher used a disposable profile with Diagram Studio enabled, both tools attached, and both Paste Sequence shortcuts unset.

`diagram studio` opened Studio. The source `flowchart TD` followed by `A["Scratch A"] --> B["Scratch B"]` rendered a two-node graph. Open viewer created its own attached frame. Viewer Zoom In changed 231% to 277% while Studio remained at 100%. Bringing Studio forward and closing its title opened the dirty confirmation with Save, Discard and Cancel. Cancel retained the exact draft, both frames and the 277% Viewer zoom. Close viewer retired only the child. [Studio](egui/p3-g17-egui-mermaid-split.jpg) · [Viewer](egui/p3-g17-egui-mermaid-viewer.jpg) · [Dirty close](egui/p3-g17-egui-mermaid-dirty-review.jpg)

Replacing the draft with `not a Mermaid graph` retained the last graph, showed the stale-preview message at line 1, column 1, and disabled visual edits. Discard on the next Studio Close retired the synthetic draft. The owned output folder remained empty. [Stale preview](egui/p3-g17-egui-mermaid-invalid.jpg)

## GPUI Search preflight

The same launcher artifact and matched profile with only Diagram Studio enabled produced no Search result for `diagram studio` in GPUI. The typed command classifier and retained Studio are present in source, while the GPUI installed provider catalog lacks `DiagramStudioPlugin`. Register the stock provider and verify the complete Search publication and activation path before using this preflight to assess the presenter. [GPUI Search capture](gpui/p3-g17-gpui-mermaid-search-missing.jpg)

## Paired Windows Studio route

December 13, 2026, stable launcher SHA-256 `049DBD29C4450F7CB393F7AF640C8D87C2FEC670BA29488158D1263226BE9BAE`. The Computer Use application was `process:G:\Repos\rust\Multi_Launcher\target\fast-dev\multi_launcher.exe`. Matched disposable profiles used only this Studio provider, both Paste Sequence shortcuts unset, a 1516 × 937 dark launcher and an 1182 × 792 native Pop Out.

Both frontends published Open Diagram Studio for `diagram studio`, opened the retained editor and rendered the synthetic Mermaid graph from the stock reference. GPUI Source and Split preserved the draft. Invalid source retained the last graph in both modes. Stock gave syntax location and disabled visual editing. GPUI reported a generic parse error and the retained preview. After restoring valid source, title Close opened Save, Discard and Cancel. Cancel kept the draft. Native Pop Out and Dock retained the exact dirty source. Discard closed Studio and GPUI returned focus to Search. The owned output directories were empty.

The attached GPUI raster clipped large nodes. Preview fit and camera, toolbox layout, Visual editing, equivalent diagnostics, saved-document behavior and the independent Viewer remain open.

- ready · [egui](egui/p3-g17-egui-paired-mermaid-ready.jpg) · [GPUI](gpui/p3-g17-gpui-paired-mermaid-ready.jpg)
- invalid · [egui](egui/p3-g17-egui-paired-mermaid-invalid.jpg) · [GPUI](gpui/p3-g17-gpui-paired-mermaid-invalid.jpg)
- dirty review · [egui](egui/p3-g17-egui-paired-mermaid-dirty-review.jpg) · [GPUI](gpui/p3-g17-gpui-paired-mermaid-dirty-review.jpg)
- dirty popout · [egui](egui/p3-g17-egui-paired-mermaid-dirty-popout.jpg) · [GPUI](gpui/p3-g17-gpui-paired-mermaid-dirty-popout.jpg)

## Paired Windows Mermaid Viewer

December 13, 2026, stable launcher SHA-256 `4717C21679D663405CF0949E153F48CCAC891369CA65F0585016BB877EDC52AE`. Both frontends used the same process-backed application ID, 1516 × 937 dark launcher and matched disposable Diagram Studio profiles with both Paste Sequence shortcuts unset.

Both frontends opened a distinct attached Viewer with the current two-node Mermaid preview. Stock Fit read 231% and Zoom In changed it to 277% while stock Studio stayed at 100%. GPUI Fit read 81% and Zoom In changed it to 98%. Dirty parent Close opened Save, Discard and Cancel. Cancel retained the child and its zoom. Focus viewer raised the same child. Close viewer left Studio and its exact draft open.

Both frontends reopened the child and retained the last good graph when the Studio source changed to `not a Mermaid graph`. GPUI moved its child to expose the parent source input. Stock reported the syntax location. GPUI reported a generic parse error. Discard on parent Close retired both windows. Subsequent typing went directly to GPUI Search. Both owned output folders were empty.

Stock scene fit and GPUI raster fit have different scales and graph layout. Native Viewer hosting, eligible parent rehosting, pan, minimap, Visual observation and compact/resize replay stay open. GPUI Studio Pop Out is guarded while the attached child is open.

- fit · [egui](egui/p304-viewer-egui-fit.jpg) · [GPUI](gpui/p304-viewer-gpui-fit.jpg)
- dirty review · [egui](egui/p304-viewer-egui-dirty-review.jpg) · [GPUI](gpui/p304-viewer-gpui-dirty-review.jpg)
- cancel retained · [egui](egui/p304-viewer-egui-cancel-retained.jpg) · [GPUI](gpui/p304-viewer-gpui-cancel-retained.jpg)
- invalid · [egui](egui/p304-viewer-egui-invalid.jpg) · [GPUI](gpui/p304-viewer-gpui-invalid.jpg)
