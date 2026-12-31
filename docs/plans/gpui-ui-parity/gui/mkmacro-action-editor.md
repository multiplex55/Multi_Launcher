# MkMacro Action Editor

## Nested visual conditions

Image/OCR/Pixel conditions use direct typed fields and the managed existing-asset list. Child results require the exact current mount and generation. Wait Image/Text/Disappear use stock presets. Native nested pickers, import and capture remain pending. [Receipts](../VALIDATION_LOG.md#radial-runtime-r1-and-mkmacro-visual-conditions)

## OCR action authoring

Find OCR, Click OCR and Read OCR use typed drafts with stock modes and bounds. Region and window selection are checked against the current draft. Installed language discovery and refresh run asynchronously, with errors and stale generations handled. Shared validation governs Apply. The [bounded Windows replay](../VALIDATION_LOG.md#b04-mkmacro-action-and-condition-sweep) verified English recognition, typed search changes and branching. Click Text and broader native acceptance remain pending. [Focused receipts](../VALIDATION_LOG.md#radial-preferences-and-mkmacro-ocr-drafts)

Test Image Search runs the shared matcher asynchronously without clicking. Matched bounds can be previewed, and nonmatch and error results provide feedback. Current draft, mount and OCR ownership guard capture and preview. [Focused verification](../VALIDATION_LOG.md#notes-preferences-and-mkmacro-image-search-testing) passed. Native acceptance remains pending.

Reference capture retains the selected region's pixels for naming and preview. Unsaved previews block competing edits and Apply until saved or cancelled. Closing the editor cancels the preview. [Focused verification](../VALIDATION_LOG.md#mkmacro-reference-capture-and-screenshot-editor-shortcuts) passed. The [Windows sweep](../VALIDATION_LOG.md#b04-mkmacro-action-and-condition-sweep) verified image hit, miss and feedback invalidation. Interactive region capture and native acceptance remain pending.

## Capture Screenshot

For GPUI editor playback, select Rectangle and File. Choose an existing local folder and enter an absolute path ending in the selected format's extension. Error refuses an existing file. Unique chooses a new filename. Store written path sets the output variable to `screenshot_path` by default. Edit the name to use another variable or clear it to disable the output.

Use Run or Debug on the entire macro. This profile accepts file screenshots with Stop on error, Delay, Set Variable and Wait for Window. Clipboard output, Overwrite, interpolated paths and other region types can still be authored and saved. GPUI refuses playback with those settings.

The [direct-open authoring checkpoint](../VALIDATION_LOG.md#file-operations-queue-and-mkmacro-direct-open-authoring) adds typed OpenFolder/OpenUrl defaults, roundtrip and validation. The native folder picker checks the current mount, draft, input and attempt. Interactive and Apply are review-backed. Focused tests passed, with no real launch. Native and visual acceptance remain pending.

The [paired Run Program replay](../VALIDATION_LOG.md#paired-run-program-authoring-replay-2026-12-19) observed step authoring and Save in both frontends and GPUI Cancel. Stock Cancel and saved Program conversion remain pending. No program executed.

G19 owns `mkmacro-action-editor`. A current step edit or configurable [Action Catalog](mkmacro-action-catalog.md) selection opens the retained action editor. `ActionEditorState` owns a typed local action draft and existing child pickers/test effects. The existing macro editor mutation applies accepted changes to the bound draft.

| Criterion | Source-backed behavior |
| --- | --- |
| MK-EDIT-01 | Preserve action-specific controls and common metadata, initial fields and validation. Existing-step edit retains exact step identity and generation. New action retains exact insertion anchor or structural selection. |
| MK-EDIT-02 | Apply checks exact accepted parent, owner, epoch, current draft and valid step/anchor. Atomic structural insertion uses the existing mutation owner. Apply mutates only the current macro draft. Cancel/close retires local work. |
| MK-EDIT-03 | Preserve independent Dock/Pop Out, draft and current owner/recording review receipts. Retire superseded child picker/test outcomes. |

Select `configurable_catalog_selection_is_transactional_and_keeps_catalog_state`, `cancelling_catalog_editor_preserves_macro_and_catalog`, `live_step_editor_reopens_from_native_parent_without_replacing_draft`, `mkmacro_detached_action_editor_finishes_only_on_retained_clicks`, `apply_uses_captured_macro_identity_not_current_selection` and `stale_replacement_and_invalid_reusable_draft_remain_transactional`. The paired replay verifies the standalone GPUI editor and native rehost, Fixed and Random Range, draft-only Apply and Cancel, and retained numeric caret. Repeat and Delay after retain selection through Pop Out and Dock. The same owner edits Key Press, Key Down and Key Up with searchable named keys and explicit raw selection, and Text with exact multiline Type/Paste drafts and transferred selection. Editable annotations, On error, key capture, Hotkey and other actions remain open. [Child hosts](../evidence/visual/mkmacro/README.md#gpui-independent-child-hosts) · [Common fields replay](../evidence/visual/mkmacro/README.md#gpui-common-step-fields) · [Single-key replay](../evidence/visual/mkmacro/README.md#gpui-single-key-action-authoring) · [Text replay](../evidence/visual/mkmacro/README.md#gpui-text-action-authoring)

### Clipboard read and input prompt drafts

## Image action authoring

Find Image and Click Image retain typed region and matcher settings. Managed asset selection and PNG import use checked chooser receipts. Collision decisions bind the exact source and destination for Replace Existing, Save As or Cancel. Click retains existing output fields. Reference capture naming/preview and search testing remain pending.


The [visual action checkpoint](../VALIDATION_LOG.md#table-files-and-mkmacro-visual-actions) adds typed CaptureScreenshot and WaitForVisualChange drafts with stock defaults, region variants and numeric bounds. Checked pickers retain field and region identity. Indexed monitor preview is available. Monitor list refresh and nonrectangle previews remain pending.

ReadClipboardText and PromptInput use typed drafts with stock defaults and fields, including multiline and copy settings. Shared variable-name validation and redacted errors govern checked Apply. Transfer observation remains attached to the accepted draft. Focused tests did not access the clipboard. Native prompt UI remains pending. [Validation receipts](../VALIDATION_LOG.md#file-operations-recovery-and-mkmacro-clipboardprompt-drafts).

### Clipboard write drafts

WriteClipboardText retains typed literal and reference values. The actual prior binding catalog and current revision govern reference selection, with shared safe diagnostics. Focused tests cover untouched values, mode switching, Apply/Cancel and multiline observer transfer without executing the clipboard effect. Native and visual acceptance remains pending. [Validation receipt](../VALIDATION_LOG.md#interrupted-file-operations-and-mkmacro-clipboard-write)

### Window action drafts

WindowActivate, WindowClose and WindowWait use typed drafts with stock defaults and exact matcher fields. Shared validation covers regex and optional wait with redacted diagnostics. Edited-field bounds preserve untouched legacy values. Help explains regex precedence. Tests used no real window effects. Native and visual acceptance remain pending. [Validation receipt](../VALIDATION_LOG.md#calendar-authoring-and-mkmacro-window-actions)

### Move, resize and window state

Typed WindowMoveResize and distinct Minimize, Maximize and Restore drafts preserve optional fields. Shared validation governs Apply and the checked matcher picker. Native and visual verification remains pending. [Validation](../VALIDATION_LOG.md#folder-size-scan-details-and-mkmacro-window-state)

Existing Break and Continue steps retain checked editing. Direct catalog insertion uses the enclosing loop context.

### Virtual desktop actions

Go To uses a typed desktop number, defaulting to 1. Legacy zero displays as 1 in the draft while the source remains unchanged until Apply. The four other virtual desktop actions insert directly through checked catalog offers. [Validation](../VALIDATION_LOG.md#table-utility-clipboard-and-mkmacro-virtual-desktops)

CaptureScreenshot and WaitForVisualChange initialize monitor descriptors for existing drafts. Refresh retires prior selections. Preview uses the stock desktop, monitor, window and client overlay modes. Native visual verification remains pending.

## Test OCR

Test OCR runs one read-only recognition or search against the exact current draft. The annotated image, geometry, selected match and selectable text are retained. Every capture mode requires an explicit desktop overlay gesture. Owned tokens and retirement prevent stale capture or test receipts from replacing current results. Native and visual verification remain pending. [Validation](../VALIDATION_LOG.md#radial-settings-and-mkmacro-test-ocr)

## Pixel action authoring

Find Pixel and Check Pixel use typed drafts with stock defaults and edited-field bounds while preserving untouched legacy values. Region, matcher, point and color pickers check ownership and retain their binding across rehost. RGB picker and swatch support color editing. Test Pixel reads through the shared backend against the current draft. Focused tests used a fake backend and performed no actual effects. Native and visual verification and formal acceptance remain pending. [Validation](../VALIDATION_LOG.md#radial-startup-restoration-and-mkmacro-pixel-actions)

## Nested visual condition pickers

Nested visual conditions use the shared region, window, point and color picker paths. Receipts bind the leaf fields, revision, mount and editor. Static review covered typed pixel targets and matcher field slices. Native and visual acceptance remain pending.

Nested image imports and reference capture reuse managed asset persistence and collision handling. Completion checks the exact nested leaf and outer editor receipt before applying the filename.

Checked macro playback hotkey authoring is included in the source checkpoint. Actual registration receipts remain pending. [Verification](../VALIDATION_LOG.md#hosted-directory-and-authoring)

GPUI instance-owned playback and recorder receipts check context, target, held state and membership. Parameter and output prompts remain unavailable through the explicit runner. Keyboard capabilities remain conditional. [Verification](../VALIDATION_LOG.md#live-radial-macro-and-screen-draw-receipts)

Owned Run and Debug support typed parameter binding and checked render tokens and target. Outputs require nested Call Macro. Global and hotkey prompting remain pending. [Verification](../VALIDATION_LOG.md#radial-package-and-explicit-macro-parameters)

The checked global prompt verifies foreground handback, route and target. Top-level outputs remain unsupported. [Verification](../VALIDATION_LOG.md#global-macro-prompt-and-gesture-origin)

Package and template workflows use checked review, async ownership and rollback. [Verification](../VALIDATION_LOG.md#macro-packages-and-gesture-sources)
