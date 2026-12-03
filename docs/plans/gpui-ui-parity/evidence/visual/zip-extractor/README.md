
# ZIP Extract and Create baseline

GUI ID ZIP Extractor (P2.04). December 3, 2026, Windows dark disposable profiles, matched 1516 × 937 physical launcher baseline. Candidate `52D922A820FE8DE1C7DA8872A1094B18B35C005EC9C7B19F524C8B55E6711ABF` from `d51aa132a`. Stock entered through the exact `zip` Search action and used native pickers against `target/zip-parity-fixture`. GPUI was probed with the same query and the ZIP plugin enabled.

- Extract [idle](egui/extract-idle.jpg), [catalog](egui/extract-catalog.jpg), and [preview](egui/extract-preview.jpg) of Deflated `alpha.txt` and `nested/beta.txt` from `sample.zip`. The root destination was the proposed vacant sibling `sample`. Preview shows output rows and a disabled Confirm and extract until acknowledgement.
- Create [idle](egui/create-idle.jpg) and [staged source](egui/create-draft.jpg). The synthetic `create-source.txt` member is 14 bytes. Its archive path is editable, with Apply and Remove on the row and validation/write controls grouped below. Create stayed disabled.
- Current [GPUI Search](gpui/search-zip.jpg) contains the exact query and no ZIP provider result. [Validation](../../../VALIDATION_LOG.md#g10-p204-zip-stock-reference-and-gpui-probe)

## Stock native preview and guarded writes

Same candidate and fixture. [Native retained preview](egui/native-preview.jpg) shows the exact entries and acknowledgement at 902 × 653 physical pixels. After acknowledgement, native extraction wrote both exact payloads. [Validated Create draft](egui/create-validated.jpg) shows the chosen vacant output and enabled Create ZIP. The resulting archive contained the exact single member. [Validation](../../../VALIDATION_LOG.md#stock-zip-guarded-writes-and-native-preview)
