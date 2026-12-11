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

## GPUI single-key action authoring

GPUI artifact `F74F2CC52E47BA63615737C09386C404B737A4753C7001AA1A7BAC83AC6C6B53` replayed the same stock fixture at 1516 × 937 and 100%. The Keyboard & Text group retained the catalog while the independent Action Editor opened each Enter default. The Key Press picker filtered to numpad, retained the selected query through Pop Out, and accepted direct replacement with `numpad 7`. The selected key and filter survived Dock. Apply returned to the same catalog and Escape from Key Down returned keyboard focus to its exact trigger. Selecting Left Shift for Key Down and Key Up produced the exact stock file, including stable step IDs. A scoped edit composed raw VK AB and Scan 1E, and Cancel preserved the saved Numpad 7 row. Cold reopen showed all three typed variants and both frontends exited 0. No key or macro was executed. [Catalog](gpui/keyboard-action-catalog.jpg) · [Key Press](gpui/key-press-editor.jpg) · [Key Down](gpui/key-down-editor.jpg) · [Key Up](gpui/key-up-editor.jpg) · [Filtered picker](gpui/key-picker-filtered.jpg) · [Native picker](gpui/key-picker-native.jpg) · [Raw draft](gpui/key-raw-draft.jpg) · [Typed draft](gpui/single-key-draft.jpg)

## GPUI Text action authoring

On 2026-12-02, GPUI artifact `0B72B83F1CAFC13EC5A392C33A2E1740E315C9577ABB4E662984231D40C911BE` used the matched Text fixture at 1516 × 937 and 100%. Text opened from the retained Keyboard & Text catalog with the multiline control ahead of Type/Paste and Step settings, and fixed Apply/Cancel. The native editor retained both Unicode lines and their selection through Pop Out. A direct replacement and Undo restored the sample. A separate full selection survived Dock and one keyboard key immediately replaced it without clicking the Text field. Cancel left the saved row unchanged. [Type draft](gpui/text-type-filled.jpg) · [Native selection](gpui/text-native-selection.jpg) · [Direct typing after Dock](gpui/text-docked-direct-input.jpg)

The controller's Unicode text injection stopped reaching both new editor instances and the cold Search field during this replay. Exact accessibility value entry recovered the Paste-mode sample, and an ordinary keyboard key independently proved the Dock focus. Native Redo did not settle conclusively. The unchanged widget transfer has separate locked clipboard-free Undo/Redo evidence. Both modes saved byte-identical stock JSON, including the newline and Unicode. Cold open projected both modes, and both processes exited 0. No step was executed. [Paste draft](gpui/text-paste-filled.jpg) · [Typed rows](gpui/text-typed-draft.jpg)

## Stock Hotkey and ordinary mouse editors

On 2026-12-02 the stock 1516 × 937 fixture opened Hotkey with `Ctrl + C`. The retained Key Picker showed the selected keys, and choosing V appended it to the ordered chord as `Ctrl + C + V`. Mouse Click opened with Screen target, X/Y 0, Left button and count 1. Its target selector also offered Active Window and Matched Window. Mouse Scroll displayed four direction choices, with Vertical Down and one notch selected by default. The drafts were canceled, no capture or effects were armed, the stock file remained byte-identical, and the fixture exited 0. [Hotkey](egui/hotkey-editor.jpg) · [Ordered picker](egui/hotkey-picker.jpg) · [Mouse Click](egui/mouse-click-editor.jpg) · [Click targets](egui/mouse-click-targets.jpg) · [Mouse Scroll](egui/mouse-scroll-editor.jpg)

The stock Mouse Scroll Save fixture selected Horizontal Left and entered three notches. Apply appended a horizontal wheel delta of `-360` after the existing Fixed 750 ms Delay. Save retained the witness macro and produced SHA-256 `B05201455519C6D96DD5CC45456C23CD1CC99F8BBEACB55AAB648C8DA16E7993`. The process exited 0. The action remained draft data and produced no wheel input. [Scroll draft](egui/mouse-scroll-draft.jpg)

A separate stock Mouse Click fixture saved a Screen target at X −120 and Y 150, with the Right button and a count of 2. The canonical step kept both signed coordinates and saved at SHA-256 `657599B1055F916E4BB8210C0316D8E38D0FA7760DD5330B8CE72497F553FD6B`. A cold reopen showed the saved row. A new Matched Window draft showed Executable, Title contains, Title regex and Class above the position controls. Cancel kept the file byte-identical. Both processes exited 0, and neither ran the macro or opened a capture control. [Screen draft](egui/mouse-click-screen-draft.jpg) · [Matched Window draft](egui/mouse-click-matched-window.jpg)

## Keyboard Run scope and Delay regression

The 2026-12-02 artifact `7801A581EF2F925DC1DBDBBD75D0EEEE758BDE5279CACAFB8A6142BB36BA99E7` completed the inert 750 ms Delay without a destination. It stopped the exact 12,000 ms Delay in the native manager and Dock retained the stopped status. A separate cold authoring profile had an unsaved Name and a saved Text Paste step. Run refused the unsupported action, Stop stayed unavailable, and Close still offered Discard for the same unsaved draft. Both files retained their original hashes and both disposable processes exited 0. No keyboard or clipboard effect was performed. Live supported Edit target handback and input remain an isolated Windows replay item. [Delay completion](gpui/keyboard-runtime-delay-regression.jpg) · [Refused Paste draft](gpui/keyboard-runtime-refused-paste.jpg)

The stock Hotkey Save fixture used the picker to append V to Ctrl+C. Apply added a step with exactly `control`, `C`, `V` in that order after the existing Delay. Save preserved the unrelated macro and wrote SHA-256 `29DBC5C196CF816E2A38ABC614C554CE9E04E5E3CFB7ACC6F0E03F68C7537B92`. The process exited 0. The chord remained draft data and was never sent. [Saved comparison draft](egui/hotkey-ordered-draft.jpg)

## GPUI ordered Hotkey authoring

At 1516 × 937 and 100% scale, artifact `EB9C0BB9FABC411AF7A5CB0012190F6B67738E17A86227729C6C506C09513BD2` opened the Hotkey action with the stock Ctrl+C default. Selecting V in the compact picker appended it. Pop Out and Dock retained the ordered keys, and Apply returned to the same catalog. The GPUI saved document matched stock SHA-256 `29DBC5C196CF816E2A38ABC614C554CE9E04E5E3CFB7ACC6F0E03F68C7537B92`. Reopening the saved row, toggling V and canceling preserved that same document. The fixture exited 0 and the chord was never sent or registered. [Default editor](gpui/hotkey-editor.jpg) · [Ordered picker](gpui/hotkey-picker.jpg) · [Native editor](gpui/hotkey-native.jpg) · [Applied draft](gpui/hotkey-ordered-draft.jpg)

## GPUI Mouse Scroll authoring

Artifact `A5D7FD59B156DDDA50552EF6B41807FCC61FCD8882B61D856D11E23B1445EC6E` opened Mouse Scroll under the retained Mouse catalog at 1516 × 937 and 100% scale. The editor started at Vertical Down and one notch. Changing the count to three before selecting Horizontal Left retained the edited count. Pop Out and Dock carried the same draft, and Apply returned to Add Action with the row summarized as Horizontal Left × 3. [Draft](gpui/mouse-scroll-draft.jpg) · [Native editor](gpui/mouse-scroll-native.jpg) · [Applied row](gpui/mouse-scroll-applied.jpg)

Save matched stock SHA-256 `B05201455519C6D96DD5CC45456C23CD1CC99F8BBEACB55AAB648C8DA16E7993`. A reopened step was changed to Vertical Up and four notches and then canceled. The original row and file were preserved. Both replay processes exited 0, and the Scroll step was never executed.

## GPUI Mouse Click authoring

Artifact `1DB612AD8B4BE4FF42D2925B9F61FEF7FFE4A39301FCA3DBAE6C7F3DF4502FC7` opened Mouse Click with the stock Screen, X/Y 0, Left, and count 1 defaults. The paired 1516 × 937 replay entered X −120, Y 150, Right and count 2. Apply returned to the retained catalog, and manager Save produced the stock SHA-256 `657599B1055F916E4BB8210C0316D8E38D0FA7760DD5330B8CE72497F553FD6B`. [Screen draft](gpui/mouse-click-screen-draft.jpg)

A separate Matched Window draft refused empty criteria and then refused an invalid regex. A full title selection transferred from attached to native and from native to attached. In both hosts, a keyboard key replaced the selected text without another click in the field. Cancel left only the saved Screen step, and the stock and GPUI processes exited 0. The replay used no capture or macro execution. [Matched Window](gpui/mouse-click-matched-window.jpg) · [Native selection](gpui/mouse-click-matched-native.jpg) · [Docked edit](gpui/mouse-click-matched-docked.jpg)

## Stock step annotations and error policy

The disposable 1516 × 937 stock fixture opened the saved Fixed 750 ms Delay step in the Action Editor. Annotations showed Label and Bookmark together, multiline Comment, and Accent above Step settings and On error. The draft saved the label `Wait for fixture`, the comment `First line` followed by a newline and `Second line`, a Blue accent, and Bookmark enabled. Stock Retry wrote three attempts and a 100 ms delay. The canonical file SHA-256 was `093C1481FB93C433BDB74D8C156CC8CB0EE0B6DD1A9CD8DD5B6BDAFF678AAB8B`, the unrelated macro stayed intact, and the process exited 0. The Delay remained an authoring fixture. [Draft](egui/step-annotations-draft.jpg) · [Saved row](egui/step-annotations-saved.jpg)

## GPUI step annotations and error policy

The matched GPUI Delay fixture saved the stock label, two-line Comment, Blue accent, enabled Bookmark and Retry defaults at the exact stock SHA-256. Artifact `8315346E4C6B1A501BEE28E010CA25CEC9F9B8A60F3720440775AF981AA038DC` cold-reopened the canonical step and showed its visible checked Bookmark and all saved values. A separate toggle and Cancel retained the same file. Both frontends exited 0. [Editor](gpui/step-annotations-draft.jpg) · [Saved row](gpui/step-annotations-saved.jpg)

In a separate Text fixture, the two-line Comment selection survived Pop Out and a keyboard key replaced it immediately while the Unicode Text payload stayed intact. Undo restored Comment. The independently selected Text payload survived Dock and direct typing replaced it while Comment stayed intact. Undo restored Text and Cancel kept the canonical file at SHA-256 `7FB87C261FE28F44130F5F285023E65B2BE797ADBE1CC46B69CC4C89622DCFD3`. The fixture exited 0. No action was run. [Native Comment](gpui/step-annotations-comment-native.jpg) · [Native Text](gpui/step-annotations-text-native.jpg) · [Docked Text](gpui/step-annotations-text-docked.jpg)

## Stock macro Identity and folder assignment

The stock 1516 × 937 fixture showed three saved folder headings followed by Unfiled. Expanded Identity put Name, two-line Description, Enabled and Folder in order. The folder chooser offered Unfiled first and retained the saved folder order. Moving **Inert Delay fixture** from First to Destination kept the exact macro selected. Its compact summary showed **Folder: Destination fixture folder**. Filtering by lowercase `árbol` matched the Unicode Description and hid the unmatched groups. [Folder choices](egui/identity-folder-choices.jpg) · [Expanded Identity](egui/identity-expanded.jpg) · [Compact summary](egui/identity-compact.jpg) · [Filtered groups](egui/identity-filtered.jpg)

Save wrote the exact two-line Description `Árbol λ` and `Second identity line`, with folder ID 62. The other macro stayed unfiled, all three folders retained their IDs and order, and the fixture exited 0. The canonical file SHA-256 was `60BC1FF1D4A5C392D200B1A0C6C235440C26825BE6F91776A6C4C26F71715A73`.

## GPUI macro Identity and folder assignment

Artifact `17A52E0000EA54781E57BE717A2468B0F5D018F2DE0E21A0F568979D7188C1D0` showed saved folders in order, including the empty folder, above Unfiled. The compact Folder dropdown kept Unfiled first and the same saved folder order. Assignment retained the selected macro, and the lower-case Description filter narrowed to the destination group. [Folder choices](gpui/identity-folder-choices.jpg) · [Expanded Identity](gpui/identity-expanded.jpg) · [Compact summary](gpui/identity-compact.jpg) · [Filtered groups](gpui/identity-filtered.jpg)

The Unicode multiline Description selection transferred through Pop Out and Dock. Direct keyboard replacement and Undo worked after each move. Save matched stock SHA-256 `60BC1FF1D4A5C392D200B1A0C6C235440C26825BE6F91776A6C4C26F71715A73`. Cold reopen returned the selected macro with its saved Description and folder. A different unsaved Description triggered the manager close decision and Discard kept the same file. Both frontends exited 0. No macro was run. [Native Description](gpui/identity-description-native.jpg) · [Docked edit](gpui/identity-description-docked.jpg) · [Discard](gpui/identity-discard.jpg)

## Stock ordinary step row commands

The stock table showed exact context actions for a flat three-step Delay macro. Duplicate selected a new copy of Middle delay. Alt+Up moved that copy above the original. Exact context Delete removed First delay without a dialog. The unrelated bookmarked Witness delay stayed last. [Row menu](egui/step-row-context.jpg) · [Moved copy](egui/step-row-copy-moved.jpg) · [Final draft](egui/step-row-final-draft.jpg)

The saved IDs were 55, 53 and 54 in that order. The separate macro and witness annotation stayed intact. The canonical file SHA-256 was `F1CFE978E05295C13421F402DB7E3EA4742FFBDE57A949E5C5EA6FA3533DC397`, and the fixture exited 0. No step was run.

## GPUI ordinary step row commands

Artifact `7B63F2F942B6A992FC55E3E3F22AA3363AD97C30CCFAD4687C949BAEF89279C6` opened the matched three-Delay fixture. The row context menu offered Duplicate, Move Up, Move Down and Delete. Duplicate selected the new Middle delay copy. Pop Out carried the selection, and native Alt+Up moved it without another click in the table. Dock retained the copy and its table keyboard focus. Exact context Delete removed First delay. Save and cold reopen matched stock IDs 55, 53 and 54 and the exact stock file hash. [Context menu](gpui/step-row-context.jpg) · [Native selection after Move Up](gpui/step-row-copy-native.jpg) · [Final draft](gpui/step-row-final-draft.jpg)

Table Enter opened the bookmarked Witness delay’s exact 1,200 ms editor and comment. A separate invalid Repeat draft received Delete in its text field, while all three rows remained. Explicit Discard left the saved file unchanged. Both frontends exited 0, and no step was run. [Repeat focus](gpui/step-row-numeric-focus.jpg)

## Stock macro folder lifecycle

The matched stock fixture appended **New Folder** to the saved sidebar groups. Its context menu offered New Macro Here, Rename Folder and Delete Folder. Rename opened a prefilled inline field and refused a case-insensitive duplicate. The valid name **Release staging Ω** applied in place. [Context menu](egui/folder-context.jpg) · [Rename](egui/folder-rename.jpg) · [Duplicate refusal](egui/folder-rename-refusal.jpg)

Deleting the populated **Destination fixture folder** reported one member and explicitly described moving members to Unfiled. Cancel kept the folder and its selected member. Confirm moved that exact member to Unfiled while preserving both macros. Save retained folder IDs 61, 63 and 64 in order at SHA-256 `C494B25688E8A81674A3E10762A474F184748F1721224718C481049C6A0DD048`. The disposable process exited 0. [Confirmation](egui/folder-delete-confirm.jpg) · [Moved member](egui/folder-deleted-members-unfiled.jpg)

## GPUI macro folder lifecycle

Artifact `DBD125685DC0FF825DD72C258E05014A5A951104323B9BF150E566FCFABC6D01` replayed the same folder creation, duplicate-name refusal, Unicode rename and exact one-member deletion. Cancel retained the original assignment. Confirm moved the selected member to Unfiled. Save wrote the exact stock bytes, and cold reopen showed the renamed folder and both unfiled macros. [Context menu](gpui/folder-context.jpg) · [Rename](gpui/folder-rename.jpg) · [Duplicate refusal](gpui/folder-rename-refusal.jpg) · [Confirmation](gpui/folder-delete-confirm.jpg) · [Moved member](gpui/folder-deleted-members-unfiled.jpg)

A separate temporary rename transferred its exact text through native Pop Out and Dock. Cancel preserved the saved bytes. Both frontends exited 0. [Native rename](gpui/folder-rename-native.jpg)

New Macro Here selected a fresh draft in **Release staging Ω**. Collapsing the folder hid its row, and filtering by the draft name exposed it again. Discard kept the saved file exact.

## Stock Mouse Move authoring

The stock 1516 × 937 fixture opened Mouse Move in the retained Action Editor with Screen X/Y 0 and Instant selected. Smooth exposed a 250 ms default duration. Active Window retained the ordinary signed coordinate controls. The matched draft saved Active Window X −25 and Y 60 with Smooth 300 ms at SHA-256 `38C85AD57DAA278CE141D6637CAE5CC78320736A651CC1928132246B172F0E13`. The fixture exited 0 without executing the step or opening a capture control. [Instant](egui/mouse-move-default.jpg) · [Default Smooth](egui/mouse-move-smooth.jpg) · [Saved draft](egui/mouse-move-active-smooth.jpg)

## GPUI Mouse Move authoring

The matched GPUI fixture showed the stock Screen, X/Y 0, Instant and 250 ms Smooth defaults. Active Window accepted X −25 and Y 60. Pop Out retained the selected last two digits of the 350 ms draft. Direct typing replaced them to produce 310. Dock retained a new selection, and direct typing produced 300 without another field click. Apply returned to the catalog and manager Save produced the exact stock bytes. [Instant](gpui/mouse-move-default.jpg) · [Default Smooth](gpui/mouse-move-smooth.jpg) · [Native draft](gpui/mouse-move-native-draft.jpg) · [Docked draft](gpui/mouse-move-active-smooth.jpg)

Applying Smooth with zero duration kept the child editor open. Cancel preserved the saved file. Cold reopen showed the exact Active Window and Smooth 300 ms row, and both frontends exited 0. This replay used the same candidate as the folder lifecycle. [Cold row](gpui/mouse-move-cold.jpg)

Corrected GPUI artifact `61A99EC8FCDE92D6750CF939F6CA8EA7B9C0EFE3F9692B7A5C532B02405E89A9` matched the stock mode toggle on the saved 300 ms step. Instant hid duration, and selecting Smooth again seeded 250 ms. Cancel left the saved 300 ms step byte-identical and both fixtures exited 0. [Stock reset](egui/mouse-move-smooth-reset.jpg) · [GPUI reset](gpui/mouse-move-smooth-reset.jpg)

### Matched Mouse Down and Mouse Up authoring baseline

Both modes used stable Windows launcher `E3381498755170E55F4D31D28548E502FD180CA2B35C2C62A111DCE77BCA7DF3`, dark 1516 × 937 at 100%, and a matched isolated macro store with one 750 ms Delay. Stock filtered Mouse adds Mouse Down and Mouse Up with one Button field, default Left and choices Right, Middle, X1 and X2. Apply returns to the same filtered catalog. The stock replay saved Mouse Down Right and Mouse Up Right as ordered steps 52 and 53 after Delay 51. GPUI offered Click, Scroll and Move in that catalog and its file retained the initial SHA-256 `19FD124B1C48ABFE61733E520AF12FDB366CF35A06E21912F97C47306D432E51`. No macro ran and no recording started. [Stock catalog](egui/dec11-mkmacro-egui-mouse-edge-catalog.jpg) · [GPUI catalog](gpui/dec11-mkmacro-gpui-mouse-edge-catalog-before.jpg) · [Stock Mouse Down](egui/dec11-mkmacro-egui-mouse-down-editor.jpg) · [Stock Mouse Up](egui/dec11-mkmacro-egui-mouse-up-editor.jpg) · [Stock Button menu](egui/dec11-mkmacro-egui-mouse-button-menu.jpg) · [Stock saved steps](egui/dec11-mkmacro-egui-mouse-edge-saved.jpg)

### Mouse Down and Mouse Up input and persistence

On stable Windows launcher `0D970C0A0D4E92DB87EA256B2E69509FA64F0AB48AEFDC1EEA70205C816E64BB`, GPUI showed the supported stock order in the filtered Mouse catalog and all five Button choices. Pointer selection chose Right for Mouse Down. Keyboard selection chose Right for Mouse Up in the 642 × 752 native Action Editor and Dock retained the value. Apply returned to the same Mouse catalog. The Mouse Click regression replay confirmed the shared dropdown preserves Screen X 25 and count 3, and Cancel discarded that draft. The two saved documents were byte-identical at SHA-256 `19EB03846CCBB3A5D66DEC9A8AF49F07144596425ACFE4243CDBB67B5CB7494C`. Cold reopen recovered both Right values. Changing a reopened Button and canceling preserved the saved hash. The GPUI manager still displayed both rows as Other action and lacked the stock new-step selection. Both are delegated for the next grouped candidate. No macro ran and no recording started. [Stock catalog](egui/dec11-mkmacro-egui-mouse-edge-catalog-corrected-pair.jpg) · [GPUI catalog](gpui/dec11-mkmacro-gpui-mouse-edge-catalog-corrected.jpg) · [GPUI Button menu](gpui/dec11-mkmacro-gpui-mouse-button-menu.jpg) · [GPUI attached Right](gpui/dec11-mkmacro-gpui-mouse-down-right.jpg) · [GPUI native Right](gpui/dec11-mkmacro-gpui-mouse-up-native-right.jpg) · [Mouse Click check](gpui/dec11-mkmacro-gpui-mouse-click-menu-regression.jpg) · [Stock saved steps](egui/dec11-mkmacro-egui-mouse-edge-saved-corrected-pair.jpg) · [GPUI saved steps](gpui/dec11-mkmacro-gpui-mouse-edge-saved.jpg) · [GPUI cold Down](gpui/dec11-mkmacro-gpui-mouse-down-cold.jpg) · [GPUI cold Up](gpui/dec11-mkmacro-gpui-mouse-up-cold.jpg)

### Stock Mouse Drag

On the same candidate and inert fixture, stock Mouse Drag opens an independent Action Editor with separate Start and Destination, both Screen 0,0, Left Button and 400 ms. The stock test build showed duplicate widget ID warnings on the two Target controls. GPUI still lacked the catalog entry. [Stock editor](egui/dec11-mkmacro-egui-mouse-drag-default.jpg) · [Stock destination control](egui/dec11-mkmacro-egui-mouse-drag-target-menu.jpg)
