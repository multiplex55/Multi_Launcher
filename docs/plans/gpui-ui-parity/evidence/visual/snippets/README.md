# Snippets visual evidence

The dark-mode Windows stock egui baseline was captured on November 29, 2026, in the established 1516 × 937 physical-pixel launcher. The attached frame was approximately 600 × 500 pixels. The locked `fast-dev` executable was built over `7a39f1a02` at SHA-256 `F5DD0E641B5A6051D23A61FCC610782717EE5238AF43783EA603DDEF66F55E87`. Capture used an owned profile with Snippets enabled and both Paste Sequence shortcuts disabled.

Use Launcher Search `cs`, select **edit snippets**, and choose **Edit** on `alpha-demo`. The store contains two synthetic rows, one with a two-line visible body and two tags and the other masked with one tag. Neither capture writes to the store or publishes clipboard content.

- [Stock saved list](egui/saved-list.jpg)
- [Stock authoring form](egui/edit-snippet.jpg)

The stock list groups Filter and Clear Filters on one line, followed by tags, a count and rows with neighboring Edit and Remove actions. The editor replaces the browse content with Alias, privacy, prompt, tags and Text in that order.

The GPUI candidate built over `5a8d358f7` used executable SHA-256 `7900B1ED5F15EA669F9953115BE7D7EB23C99C45F087EBDD78A0F048A809BF9B`, the same display and fixture, and an approximately 600 × 500 attached frame. The stock Search route now opens both list and editor after separating frame and view builders to resolve a main-thread stack overflow. GPUI currently retains the browse toolbar while editing, uses full-width Pop Out and Add actions, places row actions at variable positions, and clips ordinary bottom actions until scrolled. These are the next structural gaps.

- [GPUI saved list](gpui/saved-list.jpg)
- [GPUI authoring form](gpui/edit-snippet.jpg)

The grouped GPUI layout was verified on locked executable SHA-256 `6F6FF5864C6A2838B03DEBB6ECE715D08A6703AFC38A0BD4DFF61ED84FB8CBEF`, built over `6dfde356a`. In the same fixture and attached frame, Filter and Clear Filters share a row, Edit and Remove align across snippets, and Add, Reload and Close fit without scrolling. Edit replaces the browse controls and exposes Save, Test / Preview and Cancel at the default size. Cancel returned to the filter.

- [Grouped GPUI saved list](gpui/saved-list-grouped.jpg)
- [Grouped GPUI authoring form](gpui/edit-snippet-grouped.jpg)

The authoring-order candidate built over `7c2939c46` used executable SHA-256 `A1A633B51A8A21E4E022D862BB1876BC7ECB57EF8A0AF8DF4F4FFFB5959B451C`. Windows replay verified Alias, privacy, prompting, tags and Text in stock order, with Add tag alongside its field. The editor footer remained reachable by scrolling. Test / Preview on this plain snippet displayed the expected request to add a prompt field or automatic value. A prompted native Preview remains open.

- [GPUI authoring control order](gpui/edit-snippet-controls.jpg)

The prompted-preview candidate built over `13e2ba297` used SHA-256 `5BFA7D22A857552F28FBDE5D485AEAB5CF0F01E9754A3954AA4B790A28173F5D`. On Windows the attached editor discovered Name in the unsaved synthetic draft `Hello {{name}}`. Test / Preview required a value, expanded `River` to `Hello River`, and Return to Editor restored the draft and field. The saved fixture remained unchanged. Pop-out Preview and live clipboard publication remain open.

- [GPUI prompted Preview](gpui/prompted-preview.jpg)

The same candidate also opened the prompted draft in the native Snippets window. Test / Preview expanded `Harbor` to `Hello Harbor`. Return to Editor preserved the unsaved template. Dock retired the popup and restored `Hello {{name}}` and the Name field in the attached editor. The fixture store remained byte-exact.

- [GPUI prompted Preview in the native window](gpui/prompted-preview-popout.jpg)

The compact browse candidate built over `1ce2a31b5` used SHA-256 `EEA33462F8E43B2831FE68DB361E24508F5CB6CDE3EEE27621A6B4ADBC36B808`. At approximately 466 × 388 physical pixels, both synthetic rows and Add Snippet, Reload and Close were visible together. The list now grows to its scroll limit instead of reserving empty height for short results. Compact authoring and longer-list scrolling remain open.

- [GPUI compact saved list](gpui/saved-list-compact.jpg)

On the same compact candidate, Edit opened at approximately 466 × 388 physical pixels. Scrolling exposed the multiline Text editor and Save, Test / Preview and Cancel. A synthetic replacement entered in Text was discarded with Cancel. The original saved row returned to Browse and the fixture store stayed byte-exact.

- [GPUI compact editor and actions](gpui/edit-snippet-compact.jpg)

With 18 synthetic rows on the same compact candidate, the list scrolled to `demo-18` inside the approximately 466 × 388 frame. Filter and the bottom browse actions were visible alongside the last rows. Filtering by `demo-18` excluded neighboring rows and Edit opened the exact alias and body. The fixture stayed byte-exact.

- [GPUI compact long list after scrolling](gpui/saved-list-long-compact.jpg)

## Field preview baseline

The baseline compares stock attached and detached field preview with GPUI inline preview and the oversized detached host. [Replay](../../../VALIDATION_LOG.md#g13-p008-snippets-field-preview-baseline)

- [Stock preview](egui/field-preview.jpg)
- [Stock detached preview](egui/field-preview-detached.jpg)
- [GPUI preview before correction](gpui/field-preview-before.jpg)
- [GPUI host before correction](gpui/field-preview-host-before.jpg)
- [Corrected GPUI preview, 1518 × 969 launcher](gpui/field-preview.jpg)
- [Corrected GPUI detached preview, 602 × 532](gpui/field-preview-detached.jpg)
