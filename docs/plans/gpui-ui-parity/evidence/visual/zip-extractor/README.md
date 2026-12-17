
# ZIP Extract and Create baseline

GUI ID ZIP Extractor (P2.04). December 3, 2026, Windows dark disposable profiles, matched 1516 × 937 physical launcher baseline. Candidate `52D922A820FE8DE1C7DA8872A1094B18B35C005EC9C7B19F524C8B55E6711ABF` from `d51aa132a`. Stock entered through the exact `zip` Search action and used native pickers against `target/zip-parity-fixture`. GPUI was probed with the same query and the ZIP plugin enabled.

- Extract [idle](egui/extract-idle.jpg), [catalog](egui/extract-catalog.jpg), and [preview](egui/extract-preview.jpg) of Deflated `alpha.txt` and `nested/beta.txt` from `sample.zip`. The root destination was the proposed vacant sibling `sample`. Preview shows output rows and a disabled Confirm and extract until acknowledgement.
- Create [idle](egui/create-idle.jpg) and [staged source](egui/create-draft.jpg). The synthetic `create-source.txt` member is 14 bytes. Its archive path is editable, with Apply and Remove on the row and validation/write controls grouped below. Create stayed disabled.
- Current [GPUI Search](gpui/search-zip.jpg) contains the exact query and no ZIP provider result. [Validation](../../../VALIDATION_LOG.md#g10-p204-zip-stock-reference-and-gpui-probe)

## Stock native preview and guarded writes

Same candidate and fixture. [Native retained preview](egui/native-preview.jpg) shows the exact entries and acknowledgement at 902 × 653 physical pixels. After acknowledgement, native extraction wrote both exact payloads. [Validated Create draft](egui/create-validated.jpg) shows the chosen vacant output and enabled Create ZIP. The resulting archive contained the exact single member. [Validation](../../../VALIDATION_LOG.md#stock-zip-guarded-writes-and-native-preview)

## GPUI read-only Extract

December 3, 2026, Windows candidate `1827AB47C8411CCC4B2777824E0BFE108B2F2DC871D0D510ECF68C5A104FE876` from the source batch atop `6371cb0d4`. Owned dark profile at the shared 1516 × 937 attached baseline and same display scale. Exact `zip` Search and native picker loaded the same synthetic archive. [Catalog](gpui/extract-catalog.jpg) shows both entries and the proposed destination. [Attached preview](gpui/extract-preview.jpg) and [native preview](gpui/native-preview.jpg) show the full plan with both selected entries while the catalog is filtered to beta. GPUI preview is read-only in this checkpoint. [Validation](../../../VALIDATION_LOG.md#g10-p204-gpui-zip-extract-preview)

## GPUI confirmation and completed output

December 3, 2026, dark disposable Windows profile, candidate `87560C7D1A090EE97CF634C741FE46D97E601EE8630FEB84735233616A194E5D` atop `c3484b6e4`. The [native reviewed preview](gpui/checked-native-preview.jpg) shows the same vacant destination and two-file plan after Pop Out with confirmation enabled. The [attached completed report](gpui/extract-completed.jpg) shows two files and nine actual bytes retained after Dock at the 1516 × 937 launcher baseline. Exact byte verification and the collision replay are recorded in [Validation](../../../VALIDATION_LOG.md#g10-p204-gpui-checked-zip-extraction).

The [docked partial report](gpui/extract-cancelled.jpg) follows explicit Cancel in the native window with a separate twelve-member synthetic archive. No file was published. The created destination directory was empty after cancellation. [Validation](../../../VALIDATION_LOG.md#zip-native-active-cancellation)

## GPUI Create ZIP

December 3, 2026, dark disposable Windows profile, candidate `4A64ABD72D24BD8755AD38162FC5B8B0E0916416388E80C0A425945E7C387E1A` from the Create source batch atop `30db10d60`. Exact `zip` Search led to the retained Create tab and native Add files picker. The [native draft](gpui/create-native-draft.jpg) shows `renamed/source.txt` still unapplied, with validation and creation disabled. The [validated attached draft](gpui/create-validated.jpg) shows the applied member and chosen vacant output before publication. The final archive contained that one member with the exact source bytes. [Validation](../../../VALIDATION_LOG.md#g10-p204-gpui-create-zip)

## GPUI folder input and active cancellation

Same Windows candidate and disposable profile as GPUI Create ZIP. [Folder draft](gpui/create-folder-draft.jpg) shows the synthetic tree staged through Add folder. [Native active write](gpui/create-active.jpg) and [cancelled draft](gpui/create-cancelled.jpg) show the active write and its cancellation at 902 × 653 physical pixels. [Retained Extract preview](gpui/extract-retained-after-create.jpg) shows the original preview after Dock and the mode switch at 1516 × 937. [Validation](../../../VALIDATION_LOG.md#zip-native-create-cancellation-and-extract-retention)

## GPUI Downloads handoff

The dark Windows replay shows the [attached catalog](gpui/downloads-attached.jpg), [delivery to the existing native popup](gpui/downloads-existing-popup.jpg), and [retained catalog and keyboard focus after Dock](gpui/downloads-docked.jpg). The captures include the native frame and measure 1518 × 969 attached and 902 × 652 native. [Candidate and verification](../../../VALIDATION_LOG.md#g10-and-g11-checked-downloads-triage-to-zip)

## Paired complete output review

December 13, 2026, stable artifact `49D09F267B1C63A29960C30C64C9D472D264DFDEC490495CF1F9F230EA51BF98`. The 49-entry fixture had 51 outputs. The [stock first rows](egui/p204-full-egui-first.jpg) and [stock final witness](egui/p204-full-egui-end.jpg) established the whole-plan scroll behavior. GPUI reached the [final output using the keyboard](gpui/p204-full-gpui-keyboard-end.jpg), [panned the long path](gpui/p204-full-gpui-horizontal.jpg), and kept the position in its [native host](gpui/p204-full-gpui-native-end.jpg). A [replacement preview](gpui/p204-full-gpui-replaced-first.jpg) began at the top with confirmation disabled. [Validation](../../../VALIDATION_LOG.md#p204-zip-full-output-review)
