# Image Crop visual evidence

## Stock file Crop and Save As

The stock egui launcher loaded a generated 96 × 72 PNG through the native Open picker at `crop image`. At the 1516 × 937 launcher size the editor displayed the full image, initial 675% fit, source path, interaction hint, Reset, Select Full Image, Save As, Overwrite Current, and Cancel. The file name suggested by Save As was `crop-staircase_cropped.png`. [Stock Crop editor](egui/file-editor.jpg)

Saving to a separate scratch path closed the editor. A complete pixel comparison confirmed that all 96 × 72 output pixels matched the full selection. The input SHA-256 stayed `A4F53CF086DA1EC992CEF789B7BB344514C1070FBD95197309281AAB073B2BE1`. The owned process exited 0. The reference exercised file admission and nonreplacement Save As. Existing overwrite cancellation evidence is recorded separately. [Validation](../../../VALIDATION_LOG.md#g18-p114-stock-file-crop-and-save-as)

## GPUI file Crop

The owned 1516 × 937 GPUI launcher opened the same source. A right-handle drag set the selection to (0, 0, 75, 72). Overwrite Current opened confirmation. Cancel preserved the selection, and Save As produced all 5,400 expected RGBA pixels. The source hash stayed unchanged. GPUI uses its floating frame, a larger lower starting position, and a lighter selection border. Its magnified preview is softer than stock. [Initial editor](gpui/file-editor.jpg) · [Resized selection](gpui/resized-selection.jpg) · [Validation](../../../VALIDATION_LOG.md#g18-p114-gpui-file-crop)

## Stock Screenshot-to-Crop route

The owned stock launcher exposed `Screenshot and Clip` for `crop clip`. The route was invoked and the fixture exited 0 after Escape and Close without an editor opening or any rectangle being selected. The native overlay itself was outside the launcher accessibility tree. The implementation uses the shared rectangle overlay and captures its confirmed signed rectangle after the overlay retires. [Stock command owner](../../../../../../src/gui/actions.rs)

## GPUI accepted overwrite

The owned GPUI launcher opened a disposable copy using `crop file`, resized it to (0, 0, 69, 72), and displayed the exact duplicate path in overwrite confirmation. After explicit acceptance, all 4,968 pixels in the replacement matched the selected source rectangle. The original reference PNG was unchanged. [Exact-path confirmation](gpui/overwrite-confirmation.jpg)

## GPUI Screenshot-to-Crop cancellation

Starting Screenshot and Clip disabled the existing file editor's actions. Launcher close canceled native selection, and Save As and Close Crop became available again with the original file and the 75 × 72 selection. No live rectangle pixels were selected. [Retained file Crop](gpui/screenshot-cancel-retained.jpg) · [Validation](../../../VALIDATION_LOG.md#g18-p114-gpui-screenshot-to-crop)
