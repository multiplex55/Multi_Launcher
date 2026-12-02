# MkMacro visual evidence

On 2026-12-02, the stock reference used the locked Windows artifact `9D1481E57532E75D7BD0F69F8706A80344DFFF0502AADD838A3CA2E2FE247BC0` from `88ee99fd6`, a dark 1516 × 937 launcher at 100% scale, and a disposable canonical store. Both Paste Sequences global shortcuts were unset. The starting store contained inert macro ID 41, step ID 51 and one fixed 750 ms Delay. Its SHA-256 was `7A05AB8EE917A77FAC8C1AF1424BEBDD00BE38CECA2C641343480D2A9DFE3738`. [MkMacro](../../../gui/mkmacro.md) · [Action Catalog](../../../gui/mkmacro-action-catalog.md) · [Action Editor](../../../gui/mkmacro-action-editor.md)

| Scenario | Stock egui | GPUI |
| --- | --- | --- |
| Exact `mkmacro` entry and default 920 × 620 attached manager | [Manager](egui/manager-attached.jpg) | [Manager](gpui/manager-attached.jpg) |
| Saved macro selection with compact step table | [Selected macro](egui/manager-selected.jpg) | [Selected macro](gpui/manager-selected.jpg) |
| Add Action with Delay under Timing | [Adjacent Catalog](egui/catalog-attached.jpg) | [Catalog inside manager](gpui/catalog-attached.jpg) |
| Delay Mode, Duration and lower Apply and Cancel | [Fixed](egui/delay-fixed.jpg) | [Fixed](gpui/delay-fixed.jpg) |
| Delay Mode, Minimum and Maximum | [Random range](egui/delay-random.jpg) | [Random range](gpui/delay-random.jpg) |
| Unsaved Name in the properties panel | [Attached draft](egui/manager-dirty-properties.jpg) | [Attached draft](gpui/manager-dirty-properties.jpg) |
| Same Name and selection after native Pop Out | [Native draft](egui/manager-native-draft.jpg) | [Native draft](gpui/manager-native-draft.jpg) |
| Fixed Delay in the saved draft after Dock | [Saved Delay](egui/manager-saved-delay.jpg) | [Saved Delay](gpui/manager-saved-delay.jpg) |
| Save, Discard and Cancel for the retained dirty document | [Dirty close](egui/manager-dirty-close.jpg) | [Attached close](gpui/manager-dirty-close.jpg) · [Native close](gpui/manager-native-dirty-close.jpg) |

The Action Editor Cancel returned to the retained catalog without changing the selected macro. A new Name survived native Pop Out and Dock. Apply added the default 1000 ms Delay in the draft. Save wrote macro ID 52 with that Name and step alongside the original fixture. A later dirty close and Cancel retained the edit. Discard and exact Search reopen restored the saved Name. The final store SHA-256 was `9E9A7F53E7E2D6659E58422AF2B09596BB65405BB64EDCA4D23B52F1D879C2FC`, and the fixture exited 0. No macro ran and no recording started.

## GPUI ordinary Delay authoring

The GPUI executable `4400AFD0EC912433EAE6CF34BF21A913DBAD5413916EBB4BF2259B47333A8041` from `aa9a77acd` replayed the same fixture on Windows on 2026-12-02, at 1516 × 937 and 100% scale with accessibility active. Selection showed the original 750 ms Delay. The new Delay editor showed Fixed 1000 ms and both Random Range bounds. Cancel returned to Add Action and kept the existing step.

Pop Out to HWND 24122804 retained the new macro selection and Name caret. Typing the final two characters across Pop Out and Dock without clicking Name produced `Native Delay draft`. Apply returned to Add Action and added the 1000 ms Delay to the draft. The file was byte-identical to the initial fixture until Save. After Save, the store was byte-identical to egui's final file. Both produced macro ID 52 and retained the original ID 41 and its step 51.

Attached and native dirty close both presented the same Save, Discard and Cancel choices. Cancel retained the unsaved Name. Discard retired the corresponding host and exact Search restored `Native Delay draft`. The second reopen used the remembered native presentation, then Dock returned to the launcher. Both globals stayed disabled. GPUI exited 0 with no panic or duplicate accessibility ID, and no macro ran or recording started.

The initial GPUI manager matched the stock default size, compact upper toolbar region, left catalog, and right property and step columns. Its default location is lower, it keeps Name visible, and it exposes a smaller set of actions. The initial Add Action and Action Editor used one region inside the manager. The separate hosts were delivered in the following replay.

## Stock mixed child hosts

On 2026-12-02, the stock frontend in artifact `4400AFD0EC912433EAE6CF34BF21A913DBAD5413916EBB4BF2259B47333A8041` used the same 1516 × 937 launcher and the saved two-macro fixture. An attached manager selected the 750 ms Delay macro. The Add Action filter `Delay` and Timing result survived the catalog's Pop Out into HWND 29101468, declared at 522 × 612 including window chrome. Choosing Delay there opened its own native Action Editor, HWND 23006694, at 642 × 752. The catalog remained open and inactive while the editor was active. [Attached filtered Catalog](egui/catalog-filtered-attached.jpg) · [Native Catalog](egui/catalog-native-filtered.jpg) · [Native Fixed editor](egui/delay-native-fixed.jpg)

Random Range values 25 and 50 and the fixed Apply and Cancel footer survived Action Editor Dock. Only the Editor HWND retired. Its independent launcher frame returned while the catalog remained native, and Cancel kept the same Catalog HWND and filter. Bringing that catalog forward and docking it restored the attached Catalog with the same filter. [Native Random Range](egui/delay-native-random.jpg) · [Action Editor returned to the launcher](egui/delay-docked-from-native-catalog.jpg)

After closing the Catalog, the manager popped out to HWND 57805822. Its Add Action command opened a standalone native Catalog at HWND 49744228 and kept the previous catalog filter within the same manager session. Dock attached only the child to the launcher, leaving the manager native. Stock disables manager rehosting while a child is open. The fixture exited 0 and the saved document SHA-256 stayed `9E9A7F53E7E2D6659E58422AF2B09596BB65405BB64EDCA4D23B52F1D879C2FC`. No macro ran and no recording started. [Catalog docked with native manager](egui/catalog-docked-with-native-manager.jpg)

## GPUI independent child hosts

On 2026-12-02, the final GPUI artifact `BD9C4B3FF0BF34BF7AD787430062FA430CA2343FDC82BB60ECA23ECB3030209C` replayed the same saved fixture, dark 1516 × 937 launcher at 100% scale, and active Windows accessibility. Add Action opens on the right when the manager is attached. Action Editor opens front-left when the Catalog is attached and its Apply and Cancel stay below the scrollable body. Catalog remained visible with its controls inactive. Escape dismissed the editor and Return reopened it from the retained Catalog trigger. [Three GPUI frames](gpui/delay-fixed-children-attached.jpg) · [Three stock frames](egui/delay-fixed.jpg)

The filtered Catalog measured 522 × 612 with window chrome and Close sits below the results. It opened a native Action Editor at HWND 15797550, measuring 642 × 752 with window chrome. Dock retired only the Editor HWND and placed the editor on the launcher's right, leaving the macro table visible and Catalog HWND 23924168 available. Random Range Minimum 25 and Maximum 50 survived. Typing the last digit after Dock confirmed the same field and caret. The docked editor and Catalog each moved by title drag and resized via their own keyboard grip. [Filtered Catalog](gpui/catalog-filtered-attached.jpg) · [Native Catalog](gpui/catalog-native-filtered.jpg) · [Native Fixed](gpui/delay-native-fixed.jpg) · [Native Random Range](gpui/delay-native-random.jpg) · [Docked Action Editor](gpui/delay-docked-from-native-catalog.jpg)

Native manager HWND 63438912 opened a standalone Catalog at HWND 28707812, preserving the same manager-session `Delay` filter after Catalog Close and reopen. Catalog Dock left the manager native. An earlier functional candidate `149401B2B3C5E47FAB7F28F2AB6974251DE673AC98A18540E81ABED5456F835D` verified the filter caret over Catalog Pop Out, exact draft-only Apply from the launcher to its native manager, and independent Windows Close of native Editor and Catalog. Manager Discard preserved both saved macros byte-for-byte. Both candidates exited 0 with saved document SHA-256 `9E9A7F53E7E2D6659E58422AF2B09596BB65405BB64EDCA4D23B52F1D879C2FC`. [Docked Catalog with native manager](gpui/catalog-docked-with-native-manager.jpg)

Broader Catalog actions and Action Editor annotations and step settings remain open. The following replay covers compact property disclosure and the first shared-engine Run scope.

## Stock explicit Delay Run and Stop

On 2026-12-02, stock artifact `BD9C4B3FF0BF34BF7AD787430062FA430CA2343FDC82BB60ECA23ECB3030209C` from `c1c8856af` opened exact `mkmacro` in the dark 1516 × 937 launcher at 100% scale. A separate disposable store held only ID 41 with a fixed 750 ms Delay at step 51 and ID 42 with a fixed 12,000 ms Delay at step 52. The two starting profiles shared SHA-256 `076CD81B9D8992FA598B9728EF929D7168062174C9B06667DEF24C5AE2678B7C`, with both Paste Sequences global shortcuts unset.

Run sits in the upper toolbar after Add Action. The short Delay finished and the step acquired a completion indicator. The long Delay showed “Running: Inert stop run — step 1/1” with Stop enabled. Stop retired that run and became disabled. The native log recorded the exact macro and step stopping. Clean Run and Stop left the original file hash unchanged and the fixture exited 0. [Short ready](egui/run-short-ready.jpg) · [Short completed](egui/run-short-completed.jpg) · [Long running](egui/run-long-running.jpg) · [Long stopped](egui/run-long-stopped.jpg)

A fresh stock launch showed the compact Macro Properties summary. Show sections opened the Identity group with Name. Editing it to `Inert short run edited` and clicking Run saved that Name and ran the same 750 ms step. The unrelated long Delay was preserved. The final store SHA-256 was `7C413C4948AA4A5ECCEF7BCC7C998AF21925723BA7C67024A3B7359FBAEB9A11` and the fixture exited 0. Both executed macros contained only Delay. [Expanded properties](egui/run-properties-expanded.jpg) · [Dirty Run saved and completed](egui/run-dirty-save-completed.jpg)

## GPUI explicit Delay Run and Stop

On 2026-12-02, the GPUI candidate `014EF70F2849AF37B3A05E807A090BEC1C5B2526813DB697C29A05E1B73C8739` over `7e30fdb1b` exercised the same two inert macros at 1516 × 937 and 100% scale with accessibility active. The short Delay completed and its step showed success. The long Delay displayed the selected macro and step progress. Stop retired that exact run in both attached and native presentations, followed by the disabled Stop control. Another long run continued through manager Pop Out and completed in the native manager. Dock returned the retained manager and its terminal state to the launcher. The clean replays preserved the starting store SHA-256 and the fixture exited 0. [Ready](gpui/run-short-ready.jpg) · [Short completed](gpui/run-short-completed.jpg) · [Long running](gpui/run-long-running.jpg) · [Long stopped](gpui/run-long-stopped.jpg) · [Native long running](gpui/run-native-long-running.jpg)

Final frontend artifact `435B7FD3B7C00734B7817CFDD2BCBF499741C372B9C25EB32AF904B6BF5573BA` supplied the visible Show sections checkbox with a clickable label. Identity opened to the retained Name. Run from the edited Name saved the current draft and completed its 750 ms Delay. The unrelated 12,000 ms Delay was unchanged. Both frontends exited 0 and wrote byte-identical documents at SHA-256 `7C413C4948AA4A5ECCEF7BCC7C998AF21925723BA7C67024A3B7359FBAEB9A11`. These runs contained only Delay. [Expanded properties](gpui/run-properties-expanded.jpg) · [Dirty Run saved and completed](gpui/run-dirty-save-completed.jpg)

A final launcher-close replay began the long Delay and closed the same disposable launcher while Stop was enabled. The owned runtime logged that macro 42 and step 52 stopped, the process exited 0, and the saved file remained byte-identical.

## Stock Duplicate, Enabled and Delete

On 2026-12-02, the same stock `c1c8856af` artifact used the two-macro authoring profile and dark 1516 × 937 launcher at 100% scale. Duplicate is in the left list controls and immediately selects the appended `Inert Delay fixture Copy` draft with its own 750 ms Delay. Identity's Enabled checkbox changed the copy to Disabled, and compact properties projected Disabled with Run unavailable. [Duplicated draft](egui/manager-draft-duplicate.jpg) · [Disabled draft](egui/manager-draft-disabled.jpg)

With Require confirm for destructive actions enabled, Delete opened the stock destructive confirmation. Cancel kept the disabled copy selected. Confirm on the same row removed only the copy and selected its predecessor, `Native Delay draft`, with the unchanged 1000 ms Delay. Close still presented the stock dirty decision. Discard retired the manager, the saved file remained at `9E9A7F53E7E2D6659E58422AF2B09596BB65405BB64EDCA4D23B52F1D879C2FC`, and the fixture exited 0. No macro ran in this replay. [Delete confirmation](egui/manager-draft-delete-confirm.jpg)
## GPUI Duplicate, Enabled and Delete

On 2026-12-02, the GPUI candidate repeated the matched 1516 × 937 authoring replay. Duplicate appended and selected the 750 ms Delay copy. The Identity checkbox disabled the copy and its Run action. Escape canceled Delete, Return reopened it from the same trigger, and keyboard confirmation removed the copy and selected its predecessor. A second dirty copy survived Pop Out, cancellation of native Delete, and Dock. The attached dirty-close choice discarded it. Both original macros retained their exact bytes. [Duplicate](gpui/manager-draft-duplicate.jpg) · [Disabled](gpui/manager-draft-disabled.jpg) · [Attached confirmation](gpui/manager-draft-delete-confirm.jpg) · [Native confirmation](gpui/manager-draft-native-confirm.jpg)

In the separate inert runtime fixture, Stop remained enabled during Delete confirmation. Clicking it stopped macro 42 at Delay step 52, with the confirmation still open and the stored bytes unchanged. Both disposable processes exited 0. The replay used executable SHA-256 `50E84815B5471D09F84AC31F5CD554D23BFF6A5C8007BB5B6109ACCE1A6799BA`. [Stopped during confirmation](gpui/manager-draft-stop-confirm.jpg)

## Stock common step fields

On 2026-12-02 the stock 1516 × 937 authoring fixture showed the Enabled checkbox and numeric Repeat and Delay cells on the selected inert Delay step. The unchecked step projected Repeat 3 and Delay 25 while the Fixed action remained 750 ms. The right-side Action Editor showed the same Repeat and Delay after values in Step settings. Cancel and manager Discard preserved the original two-macro file at SHA-256 `9E9A7F53E7E2D6659E58422AF2B09596BB65405BB64EDCA4D23B52F1D879C2FC`. The fixture exited 0. [Step table](egui/step-metadata-table.jpg) · [Action Editor](egui/step-metadata-editor.jpg)

A separate disposable stock profile saved the same three edits. The canonical diff changed only Enabled, Repeat and Delay after on step 51. The stock fixture exited 0 and produced SHA-256 `4E6FB9CF466F3D4D89B95374CA0B385439F8B7686071EB6C7B01B897DBEF3F10`.

## GPUI common step fields

The 1516 × 937 GPUI fixture edited the same step. Invalid Repeat 0 disabled Save and Run, prompted on manager Close and survived cancellation and Pop Out for correction. The manager's Enabled checkbox and both numeric cells fed the child editor without changing the 750 ms action. Selecting Delay after and typing directly after Pop Out replaced 25 with 40. Selecting again and typing directly after Dock restored 25. Cancel preserved the manager value and Apply changed only the retained step. The explicit Save produced the stock bytes. [Editable table](gpui/step-metadata-table.jpg) · [Action Editor](gpui/step-metadata-editor.jpg) · [Native Action Editor](gpui/step-metadata-native-editor.jpg) · [Invalid draft decision](gpui/step-metadata-invalid-close.jpg)

The first candidate reached both row fields by keyboard but native pointer replay exposed incorrect focus on adjacent editable cells. The corrected executable `F0780D1694A1532FB5CA445D3E5FF82FBB794F19C2DEB46E25AF05328E5C5C3E` reopened the saved file and changed each exact field by mouse in attached and native presentations. Dock retained both edits, Discard preserved the saved file, and launcher Close required the same explicit decision for invalid-only text. All owned processes exited 0. The paired saved files remained byte-identical. No macro was run. [Native step table](gpui/step-metadata-native-manager.jpg)

## Stock single-key and Text action authoring

On 2026-12-02, the stock 1516 × 937 authoring fixture showed Key Press, Key Down, Key Up, Hotkey and Text in the Keyboard & Text group. Opening each single-key editor projected Enter and kept the Add Action catalog visible and inactive. The inline Key Picker filtered the typed key inventory to numpad results. Raw Windows Key inputs stayed in the same disclosure. The Text editor showed a multiline field and separate Type and Paste modes. Each editor was canceled, no action was executed, and the fixture kept its original SHA-256 `9E9A7F53E7E2D6659E58422AF2B09596BB65405BB64EDCA4D23B52F1D879C2FC` and exited 0. [Catalog](egui/keyboard-action-catalog.jpg) · [Key Press](egui/key-press-editor.jpg) · [Key Down](egui/key-down-editor.jpg) · [Key Up](egui/key-up-editor.jpg) · [Filtered Key Picker](egui/key-picker-filtered.jpg) · [Type](egui/text-type-editor.jpg) · [Paste](egui/text-paste-editor.jpg)

The matched stock Save fixture applied Key Press Numpad 7, Key Down Left Shift and Key Up Left Shift. The Catalog remained open for each next action. Canonical steps 54–56 followed the existing Fixed 750 ms Delay and kept default common settings. The second macro was unchanged. The saved file SHA-256 was `16C7D26CC1D8347442C809FF54FB97E148BC2E50EEB23E2A8C4910C44ACAE231` and the fixture exited 0. No macro was run. [Typed draft](egui/single-key-draft.jpg)

The stock Text Save fixture appended a Type step with `Málaga λ`, a newline and `Second line`, followed by a Paste step with `Élan — paste draft`. The canonical document kept the payload bytes and modes distinct, and saved at SHA-256 `7FB87C261FE28F44130F5F285023E65B2BE797ADBE1CC46B69CC4C89622DCFD3`. The fixture exited 0. Both steps remained authoring data throughout the replay. [Type draft](egui/text-type-filled.jpg) · [Paste draft](egui/text-paste-filled.jpg)
