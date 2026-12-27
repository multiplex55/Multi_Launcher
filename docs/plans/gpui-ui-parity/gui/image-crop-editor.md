# Crop Image

G18 owns `image-crop-editor`. `crop image` or `crop file` emits `crop:image` and opens the file picker. The separate screenshot crop route uses the admitted region/capture operation before converging on the same canvas. `CropDialogState` owns source and save intent. `image_crop` owns exact RGBA source-space slicing.

| Criterion | Source-backed behavior |
| --- | --- |
| CROP-IMAGE-01 | File picker admits supported PNG/JPEG/BMP, validates actual extension and decodes successfully before replacing the editor. Cancel preserves prior state. Screenshot source uses the exact current capture operation and source rectangle. |
| CROP-IMAGE-02 | Show source, dimensions and selection. Start at full image; support move, eight normalized/clamped handles, create, zoom, pan, Reset and Select Full Image. Preserve exact source-space pixels when zoom or host changes. |
| CROP-IMAGE-03 | Save As offers the source-based name or screenshot name and supported conversion. Existing path and existing-file Overwrite Current stage Confirm crop overwrite for the exact path. Cancel/X preserve source and draft. Explicit confirmation writes the current accepted crop and closes only on success. The current writer uses direct encode/write after collision detection. |
| CROP-IMAGE-04 | Keep reachable canvas and scrolling metadata/footer. Retain current editor on write/encode failure. GPUI acceptance must verify actual source/picker/decision admission and reject duplicate or retired gestures. |

Select `crop_queries_return_stable_gui_action_ids`, `crop_routes_through_the_typed_host_and_keeps_history_skipped`, `cancelled_crop_picker_result_keeps_dialog_closed`, `crop_has_exact_dimensions_and_preserves_source_pixels`, `zoom_is_presentation_only_and_does_not_change_stored_selection`, `crop_chrome_bounds_long_metadata_and_keeps_canvas_and_actions_reachable`, `collision_is_reported_before_destination_changes` and `invalid_existing_context_does_not_leave_an_empty_dialog_open`. `G18-EGUI-CROP-IMAGE-PICKER` verifies actual picker delivery, dimensions and overwrite Cancel with exact file bytes. Pointer handles, accepted output, screenshot route and GPUI remain pending.

The matched stock file fixture also verified full-selection Save As and all output RGBA pixels for a generated 96 × 72 source. [Stock evidence](../evidence/visual/image-crop/README.md)

GPUI now admits files through its owned native picker and opens the attached floating editor. The matched Windows fixture verified right-edge resize, overwrite cancellation, retained selection, Save As and exact output pixels. Screenshot input, native Pop Out/Dock, accepted replacement and native pan verification remain open. [GPUI evidence](../evidence/visual/image-crop/README.md#gpui-file-crop)

An explicit overwrite of a disposable duplicate also passed. Confirmation identified the exact path and all 4,968 replacement pixels matched the selected source rectangle. [Overwrite evidence](../evidence/visual/image-crop/README.md#gpui-accepted-overwrite)

Screenshot and Clip now uses the stock native selector and delivers the checked signed capture into the same Crop canvas. Native close-triggered cancellation preserved the loaded file and selection. Successful capture and selector-local Escape still need an owned native replay. [Validation](../VALIDATION_LOG.md#g18-p114-gpui-screenshot-to-crop)

Stock file and screenshot Crop call the same attached, movable and resizable window. The matched reference exposed the attached window and no native presentation controls. The attached presentation is the Crop windowing target under the [windowing contract](../DAILY_DRIVER_WINDOWING.md). Middle-button pan remains open for native verification.

The shared Crop canvas now measures and retains its initial fit. Paired Windows verified local Reset and exact full-selection PNG output. GPUI frame shrink kept the same zoom and source coordinates before Reset recomputed the fit. Compact default placement and output controls remained reachable in both frontends. [Paired fit evidence](../evidence/visual/image-crop/README.md#paired-fit-resize-and-reset)

## Zoom, pan bounds and exact output

Windows replay verified line-wheel zoom near the cursor, Reset, separate metadata scrolling and crop selection retained through compact resize. The saved image matched the exact selected source pixels. Held middle drag and full visual acceptance remain open. [Evidence](../VALIDATION_LOG.md#g18-p114-image-crop-zoom-and-pan-bounds)

## Screenshot-source replay

Both frontends cropped a disposable launcher header and exported a 168 × 70 image. GPUI also replaced a file-backed crop with a capture from the owned grid and saved to a separate output. Both source grids remained unchanged. Rendering, Search access while file Crop is open, and launcher Escape behavior differed or remain unverified for physical input. [Evidence](../VALIDATION_LOG.md#g18-p114-image-crop-screenshot-source-replay)
