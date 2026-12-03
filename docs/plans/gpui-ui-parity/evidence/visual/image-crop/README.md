# Image Crop visual evidence

## Stock file Crop and Save As

The stock egui launcher loaded a generated 96 × 72 PNG through the native Open picker at `crop image`. At the 1516 × 937 launcher size the editor displayed the full image, initial 675% fit, source path, interaction hint, Reset, Select Full Image, Save As, Overwrite Current, and Cancel. The file name suggested by Save As was `crop-staircase_cropped.png`. [Stock Crop editor](egui/file-editor.jpg)

Saving to a separate scratch path closed the editor. A complete pixel comparison confirmed that all 96 × 72 output pixels matched the full selection. The input SHA-256 stayed `A4F53CF086DA1EC992CEF789B7BB344514C1070FBD95197309281AAB073B2BE1`. The owned process exited 0. The reference exercised file admission and nonreplacement Save As. Existing overwrite cancellation evidence is recorded separately. [Validation](../../../VALIDATION_LOG.md#g18-p114-stock-file-crop-and-save-as)
