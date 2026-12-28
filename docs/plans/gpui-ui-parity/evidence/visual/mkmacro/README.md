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

### Manual Mouse Drag and corrected manager rows

Stable launcher `3F589557269A24DD7D324CEC72976E81971B429464B4311F165D2913A1B138ED` showed the stock defaults in both frontends. GPUI entered Start Screen (−25, 60), Destination Active Window (10, 35), Right and 350 ms. Typing the final zero in the native Action Editor proved duration focus survived Pop Out. Dock retained focus and values. Apply returned to the same filtered catalog and selected the new step in the manager. Mouse Down and Mouse Up now show their stock names and exact Right details. Cold reopen recovered all Drag values. An alternate canceled pair of matchers showed Start title text and Destination regex remaining independent. The GPUI saved file and an isolated copy cold-opened in stock retained SHA-256 `4CDB4A913BC8D36468A1383C24DC0275A875D8674BBCBF796A886D3DF79814FC`. Stock target dropdowns showed duplicate widget IDs and did not open during the attached and native controller replay, so equivalent independent authoring was checked through stock readback of the GPUI file. GPUI still wraps Manager Drag details where stock truncates. [Stock defaults](egui/dec11-mkmacro-egui-drag-new-build.jpg) · [Stock native defaults](egui/dec11-mkmacro-egui-drag-native-default.jpg) · [GPUI defaults](gpui/dec11-mkmacro-gpui-mouse-drag-default.jpg) · [GPUI native draft](gpui/dec11-mkmacro-gpui-mouse-drag-native-draft.jpg) · [Docked draft](gpui/dec11-mkmacro-gpui-mouse-drag-docked.jpg) · [Apply and retained catalog](gpui/dec11-mkmacro-gpui-mouse-drag-apply.jpg) · [Selected saved row](gpui/dec11-mkmacro-gpui-mouse-drag-saved.jpg) · [Stock cold manager](egui/dec11-mkmacro-egui-drag-roundtrip-manager.jpg) · [Corrected Mouse Down and Up](gpui/dec11-mkmacro-gpui-mouse-edge-captions.jpg) · [GPUI cold editor](gpui/dec11-mkmacro-gpui-drag-cold.jpg) · [Stock cold editor](egui/dec11-mkmacro-egui-drag-roundtrip-editor.jpg) · [Separate GPUI matchers](gpui/dec11-mkmacro-gpui-drag-matchers.jpg)

Stock Pick Position armed on the exact Start endpoint and showed the positioning instructions. Rapid controller Enter, click and drag did not produce a captured point in that replay. Escape returned to the retained catalog without applying. Keep positive stock physical capture and GPUI Pick Window and region authoring open. [Stock armed](egui/dec11-mkmacro-egui-drag-pick-armed.jpg) · [Stock Escape](egui/dec11-mkmacro-egui-drag-pick-escape.jpg)

### Position Capture input and fixture comparison

On GPUI launcher `FAC3FAA54DA1C4D000BE1B80DED2273A1DD8CDFD3504E3094E0D0E2383C3CC72`, Enter captured Screen Start (122, 453), leaving Destination (10, 35). Escape canceled Destination capture while keeping the editor and those values. A native in-editor click captured Active Window Destination (359, 274) while retaining Start. Mouse Move used the same Screen picker, and Mouse Click captured Screen (1317, 575) during a drag in the owned synthetic Parity Coordinate Target. An Active Window attempt over the foreign fixture left its coordinate pair untouched. A separate armed Dock retired the native editor but also wrote the Dock position, revealing a race to fix before closure. The capture hint clipped its last words. The matched stock controller did arm Screen capture and showed its instructions but did not capture the rapid click on the same fixture. [Stock armed](egui/dec11-mkmacro-egui-move-pick-armed.jpg) · [Stock external attempt](egui/dec11-mkmacro-egui-move-pick-external-unobserved.jpg) · [GPUI armed](gpui/dec11-mkmacro-gpui-drag-pick-armed.jpg) · [GPUI Screen Start](gpui/dec11-mkmacro-gpui-drag-pick-start.jpg) · [Escape](gpui/dec11-mkmacro-gpui-drag-pick-escape.jpg) · [Native Active Window Destination](gpui/dec11-mkmacro-gpui-drag-pick-destination.jpg) · [Mouse Move](gpui/dec11-mkmacro-gpui-move-pick-confirmed.jpg) · [Mouse Click in-pane](gpui/dec11-mkmacro-gpui-click-pick-confirmed.jpg) · [Mouse Click external](gpui/dec11-mkmacro-gpui-click-pick-external.jpg) · [Foreign Active Window attempt](gpui/dec11-mkmacro-gpui-click-pick-foreign.jpg)

### Corrected capture instructions, rehost cancellation and Details density

On `C2065D976ED94F14499954A75C7FD71D66BEC73271794421136D447BE7694193`, GPUI wrapped the complete amber instructions at compact width. Pop Out and Dock from an armed capture canceled it and preserved Start (−25, 60) and Destination (10, 35). In-pane confirmation still worked. Clicking outside the editor on the same launcher left the capture armed, which required a scoped root listener follow-up. Details now fits one line and the full Drag description shows on hover. A click selected the exact row and right-click kept its row menu. [Stock Details](egui/dec11-mkmacro-egui-details-tooltip.jpg) · [GPUI Details](gpui/dec11-mkmacro-gpui-details-compact.jpg) · [Full tooltip](gpui/dec11-mkmacro-gpui-details-tooltip.jpg) · [Row menu](gpui/dec11-mkmacro-gpui-details-context.jpg) · [Attached capture instructions](gpui/dec11-mkmacro-gpui-picker-wrapped.jpg) · [Native capture instructions](gpui/dec11-mkmacro-gpui-picker-native-wrapped.jpg) · [Pop Out](gpui/dec11-mkmacro-gpui-picker-pop-cancel.jpg) · [Dock](gpui/dec11-mkmacro-gpui-picker-dock-cancel.jpg) · [Same-launcher gap](gpui/dec11-mkmacro-gpui-picker-same-root-outside.jpg)

### Matched Window candidate picker baseline

Both frontends on `C2065D` used the owned stable fixture executable `multi_launcher_test_fixture.exe` SHA-256 `6A5CFE9E08A03A0747CBB325F5B8818D5D44240BFECDC6ACE5BCDCE2E5FC0C3C`. One process exposed Parity Matcher A and B with the same executable and class. Stock Choose Window opened an independent attached 720 × 600 list. Filtering showed only the two synthetic windows. Choosing A opened Window Target with Executable and Title contains checked, Regex and Class unchecked and the process path displayed. Pop Out retained the preview at 722 × 632. Use Target retired only the picker and placed the exact executable and A title in the existing draft. The saved typed Mouse Move used those two criteria and offset (0, 0) at SHA-256 `6CAB06D2125DDDBF02C52B05CED4B5660D24B3BEDA3CFCD892EE921F89EA096A`. GPUI exposes the four matcher fields but lacked Choose Window. [Stock trigger](egui/dec11-mkmacro-egui-choose-window-trigger.jpg) · [Stock filtered list](egui/dec11-mkmacro-egui-window-picker-filtered.jpg) · [Stock preview](egui/dec11-mkmacro-egui-window-picker-preview.jpg) · [Stock native preview](egui/dec11-mkmacro-egui-window-picker-native.jpg) · [Stock draft result](egui/dec11-mkmacro-egui-window-picker-result.jpg) · [GPUI baseline](gpui/dec11-mkmacro-gpui-choose-window-before.jpg)

### Launcher root capture and rehost

- GPUI captured a point [outside the attached editor](gpui/dec11-mkmacro-gpui-picker-root-confirm.jpg) and [over the launcher menu](gpui/dec11-mkmacro-gpui-picker-root-menu-suppressed.jpg). Armed rehost [preserved both coordinates](gpui/dec11-mkmacro-gpui-picker-root-rehost-retained.jpg).
- The owned fixture drag left [stock](egui/dec11-mkmacro-egui-picker-root-match-external.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-picker-root-match-external.jpg) armed. A subsequent GPUI replay [captured a screen point](gpui/dec11-mkmacro-gpui-picker-root-external-confirmed.jpg).

### Initial Choose Window comparison

The same `E954AC` launcher and two owned fixture windows produced the [stock list](egui/dec11-mkmacro-egui-window-picker-filtered-matched-first.jpg) and [GPUI list](gpui/dec11-mkmacro-gpui-window-picker-filtered-first.jpg). Stock selected Matcher A and opened its [preview](egui/dec11-mkmacro-egui-window-picker-preview-matched-first.jpg). GPUI selected the exact row, then aborted while building the preview accessibility tree. GPUI also used full-width action buttons and centered candidate rows. The stock [collapsed picker](egui/dec11-mkmacro-egui-window-picker-collapsed.jpg) retained its top-left position and shrank to about 202×43.

### Corrected Choose Window authoring

- The corrected paired launcher moved the GPUI attached picker to the stock origin (795,336) at 720×600. Compare the filtered [stock list](egui/dec11-mkmacro-egui-window-picker-filtered-corrected.jpg) and [GPUI list](gpui/dec11-mkmacro-gpui-window-picker-filtered-corrected.jpg), then [stock Preview](egui/dec11-mkmacro-egui-window-picker-preview-corrected.jpg) and [GPUI Preview](gpui/dec11-mkmacro-gpui-window-picker-preview-corrected.jpg). GPUI uses aligned columns and compact controls. Search and Preview field heights, footer spacing and Pick From Screen remain open.
- The [stock native picker](egui/dec11-mkmacro-egui-window-picker-native-corrected.jpg) and [GPUI native picker](gpui/dec11-mkmacro-gpui-window-picker-native-corrected.jpg) were both 722×632. GPUI [Dock](gpui/dec11-mkmacro-gpui-window-picker-docked-corrected.jpg) returned the same Matcher A preview. [Native title-bar Close](gpui/dec11-mkmacro-gpui-window-picker-native-close-corrected.jpg) discarded a Matcher B preview and focused the original Matcher A draft.
- GPUI [collapse](gpui/dec11-mkmacro-gpui-window-picker-collapsed-corrected.jpg) retained search. Actual title drag moved the picker and a [corner resize](gpui/dec11-mkmacro-gpui-window-picker-compact-corrected.jpg) left the footer visible. [Invalid regex](gpui/dec11-mkmacro-gpui-window-picker-invalid-corrected.jpg) disabled Use Target. Back and Refresh returned the query and invalidated selection.
- Use Target [filled Mouse Move](gpui/dec11-mkmacro-gpui-window-picker-result-corrected.jpg) and the [cold reopen](gpui/dec11-mkmacro-gpui-window-picker-cold-corrected.jpg) retained the matcher. Separate Use Target actions filled [Drag Destination](gpui/dec11-mkmacro-gpui-window-picker-drag-destination-corrected.jpg) and [Drag Start](gpui/dec11-mkmacro-gpui-window-picker-drag-start-corrected.jpg); Cancel preserved the stored file.

### Pick From Screen and matched position baseline

- Paired list controls in [stock](egui/dec11-mkmacro-egui-screen-list-corrected.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-screen-list-corrected.jpg) led to [stock armed](egui/dec11-mkmacro-egui-screen-armed-corrected.jpg) and [GPUI armed](gpui/dec11-mkmacro-gpui-screen-armed-corrected.jpg). Actual interaction with the owned external fixture brought Matcher B into [stock Preview](egui/dec11-mkmacro-egui-screen-result-corrected.jpg) and [GPUI Preview](gpui/dec11-mkmacro-gpui-screen-result-corrected.jpg). The corrected GPUI Preview uses 24px fields, 64px rows and 28px footer controls. Field fill and exact list search height remain visibly different.
- GPUI [Back](gpui/dec11-mkmacro-gpui-screen-back-corrected.jpg) retained the query. One Escape from [attached](gpui/dec11-mkmacro-gpui-screen-escape-attached-corrected.jpg) or [native armed](gpui/dec11-mkmacro-gpui-screen-native-armed-corrected.jpg) returned to the unchanged [original draft](gpui/dec11-mkmacro-gpui-screen-escape-native-corrected.jpg). Use Target filled the same matcher in [stock](egui/dec11-mkmacro-egui-screen-used-corrected.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-screen-used-corrected.jpg) before explicit Apply and Save.
- For the next Matched Window Pick Position slice, stock [armed](egui/dec11-mkmacro-egui-matched-position-armed.jpg) with an existing Matcher B. External click [captured](egui/dec11-mkmacro-egui-matched-position-confirmed.jpg) client coordinates (133,87) on B. The same executable and class in A received a [wrong-window refusal](egui/dec11-mkmacro-egui-matched-position-refused.jpg) and stock retained the point and matcher.

### Matched Window coordinates and stock Click Within Region

- The stable pair retained Matcher B during [stock capture](egui/dec11-mkmacro-egui-matched-position-armed-corrected.jpg) and [GPUI capture](gpui/dec11-mkmacro-gpui-matched-position-armed-corrected.jpg), then delivered the same client (133,87) in [stock](egui/dec11-mkmacro-egui-matched-position-confirmed-corrected.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-matched-position-confirmed-corrected.jpg). The wrong title showed the same wrapped refusal in [stock](egui/dec11-mkmacro-egui-matched-position-refused-corrected.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-matched-position-refused-corrected.jpg). Both X/Y and the matcher survived.
- GPUI [local Escape](gpui/dec11-mkmacro-gpui-matched-position-escape-corrected.jpg) retained both values. Armed Pop Out opened the [native Action Editor](gpui/dec11-mkmacro-gpui-matched-position-native-corrected.jpg) with the same matcher and point. The subsequent armed Dock also retired capture and kept the coordinates.
- The Click Within Region stock catalog opened [the default screen rectangle](egui/dec11-mkmacro-egui-region-default.jpg). A native shield drag inside the owned fixture selected [1210,740,110,95](egui/dec11-mkmacro-egui-region-selected.jpg). Preview showed the four yellow border segments and Cancel discarded the rectangle.

The same 339F5B candidate verified [Mouse Click](gpui/dec11-mkmacro-gpui-matched-position-click-origin.jpg) at (148,94) with Left/1 and [both Drag endpoints](gpui/dec11-mkmacro-gpui-matched-position-drag-both-origins.jpg) independently at (99,79) and (184,113) with Right/350 ms. Cancel left the fixture at the preceding paired Save hash.

### Macro Properties Playback baseline

Stock opens with [compact properties](egui/dec11-mkmacro-egui-playback-compact.jpg). Show sections and Playback reveal the [stock control group](egui/dec11-mkmacro-egui-playback-all-controls.jpg) in the properties scroll pane. The group has a Speed rail and numeric value, Random Delay in milliseconds and Random Offset in pixels.

### Click Within Region native authoring

- The final stable pair opened the [stock rectangle controls](egui/dec11-mkmacro-egui-region-default-final.jpg) and [GPUI controls](gpui/dec11-mkmacro-gpui-region-default-final.jpg). The same shield drag returned (1210,740,110,95) in [stock](egui/dec11-mkmacro-egui-region-selected-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-region-selected-final.jpg), including all four digits of X. Both showed the same four outline strips on Preview.
- GPUI [Escape](gpui/dec11-mkmacro-gpui-region-escape-final.jpg) retired the shield and left the editor and default rectangle intact. Paired authoring set Right, 2 clicks and 3 pixels padding in [stock](egui/dec11-mkmacro-egui-region-edited-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-region-edited-final.jpg). The values survived GPUI [Pop Out](gpui/dec11-mkmacro-gpui-region-native-final.jpg), Dock and [cold reopen](gpui/dec11-mkmacro-gpui-region-cold-final.jpg).

### Macro Properties Playback authoring

- The paired cold reopen showed 125 percent, 23 ms and 7 px in [stock](egui/dec11-mkmacro-egui-playback-values-corrected.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-playback-values-corrected.jpg). The final layout kept all digits visible at the [three upper limits](gpui/dec11-mkmacro-gpui-playback-limits-corrected.jpg).
- The [speed rail drag](gpui/dec11-mkmacro-gpui-playback-slider-final.jpg) updated the numeric field. [Pop Out](gpui/dec11-mkmacro-gpui-playback-native-first.jpg) and Dock retained pending values. Switching to the [other macro](gpui/dec11-mkmacro-gpui-playback-witness-first.jpg) preserved its defaults. [Discard](gpui/dec11-mkmacro-gpui-playback-discard-final.jpg) left the saved bytes intact.
- The settled region action appears on one line and exposes the [complete tooltip](gpui/dec11-mkmacro-gpui-region-action-truncated.jpg).

### Flat step selection and Focus Steps references

- The original four-step [stock table](egui/dec11-mkmacro-egui-multiselect-default.jpg) and [GPUI table](gpui/dec11-mkmacro-gpui-multiselect-default-before.jpg) use the same macro fixture. The [stock context menu](egui/dec11-mkmacro-egui-multiselect-context.jpg) shows additional commands beyond the [GPUI menu](gpui/dec11-mkmacro-gpui-multiselect-context-before.jpg).
- Single-row Duplicate placed the Charlie copy directly after the original in [stock](egui/dec11-mkmacro-egui-multiselect-duplicate-baseline.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-multiselect-duplicate-first.jpg). GPUI [Pop Out](gpui/dec11-mkmacro-gpui-multiselect-duplicate-native-first.jpg) and Dock kept the copy selected. Keyboard Delete removed it and selected Delta in [stock](egui/dec11-mkmacro-egui-multiselect-delete-baseline.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-multiselect-delete-first.jpg). When the Repeat field had focus, [Delete stayed in the field](gpui/dec11-mkmacro-gpui-multiselect-inline-delete-first.jpg).
- The 36-step stock fixture opens with [Playback expanded](egui/dec11-mkmacro-egui-focus-expanded-first.jpg). [Focus Steps](egui/dec11-mkmacro-egui-focus-on-first.jpg) keeps the summary and table visible, and the [native host](egui/dec11-mkmacro-egui-focus-native-first.jpg) retains the selected step. After Dock, turning Focus Steps off [restores Playback](egui/dec11-mkmacro-egui-focus-restored-first.jpg).
- Stock [Duplicate near the viewport edge](egui/dec11-mkmacro-egui-duplicate-edge-menu-first.jpg) moved the selected copy of Delay 25 [into the middle of the viewport](egui/dec11-mkmacro-egui-duplicate-edge-reveal-first.jpg).

### GPUI Focus Steps and centered Duplicate

- GPUI [Playback open](gpui/dec11-mkmacro-gpui-focus-expanded-final.jpg) with step 3 selected. [Focus Steps](gpui/dec11-mkmacro-gpui-focus-on-final.jpg) keeps that selection and more visible rows. [Pop Out](gpui/dec11-mkmacro-gpui-focus-native-final.jpg), [Dock](gpui/dec11-mkmacro-gpui-focus-dock-final.jpg) and [restoration](gpui/dec11-mkmacro-gpui-focus-restored-final.jpg) kept the exact step and the Playback disclosure.
- In the same 36-step fixture, [GPUI menu Duplicate at the edge](gpui/dec11-mkmacro-gpui-duplicate-edge-menu-final.jpg) moved the selected copy of Delay 25 [to the center](gpui/dec11-mkmacro-gpui-duplicate-edge-reveal-final.jpg). [Ctrl+D](gpui/dec11-mkmacro-gpui-duplicate-keyboard-final.jpg) revealed the copy of Delay 32 as far as the lower edge allowed.
- The stable paired cold start showed Focus Steps and Show sections still checked in [stock](egui/dec11-mkmacro-egui-focus-cold-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-focus-cold-final.jpg). The table pitch now matches stock at 33 px. Details truncation, persistent column headings during scroll and the full menu and manager chrome remain open.

### Exact row Edit and Insert with independent step scrolling

- [Stock Edit](egui/dec11-mkmacro-egui-row-context-edit-final.jpg) and [GPUI Edit](gpui/dec11-mkmacro-gpui-row-context-edit-final.jpg) both show Charlie and its 750 ms duration. GPUI [context commands](gpui/dec11-mkmacro-gpui-row-context-menu-final.jpg) operate on that row. Two 1000 ms Delay insertions flank Charlie in [stock](egui/dec11-mkmacro-egui-row-context-both-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-row-context-both-final.jpg), with the original still selected.
- GPUI [Pop Out](gpui/dec11-mkmacro-gpui-row-context-rehost-final.jpg) kept the draft intact. Dock, Save and [cold reopen](gpui/dec11-mkmacro-gpui-row-context-cold-final.jpg) retained the six rows. The [wider table](gpui/dec11-mkmacro-gpui-row-context-wide-final.jpg) shows the full durations. At minimum width, the [Edit button remains usable](gpui/dec11-mkmacro-gpui-row-context-compact-edit-final.jpg).
- The [mouse wheel](gpui/dec11-mkmacro-gpui-fixed-header-wheel-final.jpg) and [native scrollbar thumb](gpui/dec11-mkmacro-gpui-fixed-header-thumb-final.jpg) move the step body while headings stay fixed. [Centered Duplicate](gpui/dec11-mkmacro-gpui-fixed-header-duplicate-final.jpg) uses the same body viewport. [Dock](gpui/dec11-mkmacro-gpui-fixed-header-dock-final.jpg) retains the offset. In the compact manager, [Playback scrolls independently](gpui/dec11-mkmacro-gpui-fixed-header-compact-property-scroll-final.jpg), with the Details heading wrap still reducing the visible first row.
- A [dirty-close confirmation over disabled numeric controls](gpui/dec11-mkmacro-gpui-discard-scrolled-prompt-final.jpg) accepted [Discard](gpui/dec11-mkmacro-gpui-discard-scrolled-closed-final.jpg) without changing the macro file.

### Enable, Disable and exact step breakpoints

- [Stock Disable](egui/dec11-mkmacro-egui-row-toggle-disable-final.jpg) and [GPUI Disable](gpui/dec11-mkmacro-gpui-row-toggle-disable-final.jpg) apply to Alpha. [Stock Enable](egui/dec11-mkmacro-egui-row-toggle-enable-final.jpg) and [GPUI Enable](gpui/dec11-mkmacro-gpui-row-toggle-enable-final.jpg) apply to Bravo.
- Clicking Charlie's marker retains Bravo as the selected row in [stock](egui/dec11-mkmacro-egui-row-toggle-marker-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-row-toggle-marker-final.jpg). Delta's context command adds its breakpoint. [Stock](egui/dec11-mkmacro-egui-row-toggle-breakpoints-final.jpg) renders active markers as small red outlined squares in this capture, while the same authored glyph in [GPUI](gpui/dec11-mkmacro-gpui-row-toggle-native-final.jpg) renders as round red dots.
- [GPUI compact](gpui/dec11-mkmacro-gpui-row-toggle-compact-final.jpg) shows a one-line header. At minimum width with properties open, a full row fits and the truncated Details heading exposes its [full tooltip](gpui/dec11-mkmacro-gpui-row-toggle-compact-tooltip-final.jpg).
- [Cold reopen](gpui/dec11-mkmacro-gpui-row-toggle-cold-final.jpg) retains both breakpoints and the enabled flags. The [inline checkbox](gpui/dec11-mkmacro-gpui-row-toggle-inline-final.jpg) changes Alpha while Delta stays selected. [Discard](gpui/dec11-mkmacro-gpui-row-toggle-discard-final.jpg) preserves the saved file.

### Annotation context route and empty Runtime Inspector

- [Stock context Edit annotations](egui/dec11-mkmacro-egui-annotations-menu-final.jpg) and [GPUI context Edit annotations](gpui/dec11-mkmacro-gpui-annotations-menu-final.jpg) open the ordinary Action Editor for Bravo. Both [stock](egui/dec11-mkmacro-egui-annotations-authored-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-annotations-authored-final.jpg) saved the same Unicode label, two-line comment and bookmark. Stock displays fallback boxes for the two Japanese characters. GPUI shows the original characters, and both stores preserve the exact text.
- The GPUI edit [survives native rehost](gpui/dec11-mkmacro-gpui-annotations-native-final.jpg) and [saves the exact row](gpui/dec11-mkmacro-gpui-annotations-saved-final.jpg). [Cancel](gpui/dec11-mkmacro-gpui-annotations-cancel-final.jpg) leaves the alternate Charlie draft and the saved document separate.
- The Runtime Inspector is visible while collapsed in [stock](egui/dec11-mkmacro-egui-inspector-collapsed-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-inspector-collapsed-final.jpg). Its expanded guidance matches in [stock](egui/dec11-mkmacro-egui-inspector-expanded-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-inspector-expanded-final.jpg). GPUI retains the disclosure in its [native host](gpui/dec11-mkmacro-gpui-inspector-native-final.jpg) and after [Dock and compact resize](gpui/dec11-mkmacro-gpui-inspector-compact-final.jpg), with the first step row fully visible.
- The native screenshot shows the alternating row fills and the same red square marker as stock. The attached screenshot shows the marker correctly, while row stripes still blend into the floating panel's background.

### Read-only block projection and folding

- The expanded nested Repeat fixture in [stock](egui/dec11-mkmacro-egui-fold-expanded-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-fold-expanded-final.jpg) shows the same physical row order. Actual unchanged attached row samples alternate RGB (31,30,35) and (24,23,28) in both.
- Inner collapse keeps rows 1, 2, 3, 6 and 7 in [stock](egui/dec11-mkmacro-egui-fold-inner-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-fold-inner-final.jpg). Outer collapse keeps rows 1 and 7 in [stock](egui/dec11-mkmacro-egui-fold-outer-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-fold-outer-final.jpg). Reopening restores the inner fold in [stock](egui/dec11-mkmacro-egui-fold-restored-inner-final.jpg) and after GPUI Dock in [GPUI](gpui/dec11-mkmacro-gpui-fold-restored-inner-final.jpg).
- The [sibling macro](gpui/dec11-mkmacro-gpui-fold-witness-final.jpg) stays fully expanded. GPUI [Pop Out](gpui/dec11-mkmacro-gpui-fold-native-final.jpg) keeps the outer fold. Its controls remain usable [at minimum width](gpui/dec11-mkmacro-gpui-fold-compact-final.jpg) and a truncated caption exposes the [full tooltip](gpui/dec11-mkmacro-gpui-fold-compact-tooltip-final.jpg).
- Closing GPUI [while folded](gpui/dec11-mkmacro-gpui-fold-before-cold-final.jpg) and [cold reopening](gpui/dec11-mkmacro-gpui-fold-cold-final.jpg) starts expanded. An [unclosed Repeat](gpui/dec11-mkmacro-gpui-fold-unclosed-final.jpg) remains visible without a fold control.

### Semantic diagnostics and exact source navigation

- [Stock](egui/dec11-mkmacro-egui-diagnostics-expanded-first.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-diagnostics-expanded-first.jpg) reported the same unclosed Repeat and duplicate label findings. The [GPUI tooltip](gpui/dec11-mkmacro-gpui-diagnostics-error-first.jpg) shows the canonical error code and switches to the macro that owns the error.
- The nested duplicate row starts hidden in [stock](egui/dec11-mkmacro-egui-diagnostics-folded-first.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-diagnostics-folded-first.jpg). Choosing its warning opens both ancestors and selects physical row 4 in [stock](egui/dec11-mkmacro-egui-diagnostics-nested-source-first.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-diagnostics-nested-source-first.jpg).
- GPUI [Pop Out](gpui/dec11-mkmacro-gpui-diagnostics-native-first.jpg) and Dock retain the list and selection. Applying a unique label to row 4 in the [held draft](gpui/dec11-mkmacro-gpui-diagnostics-held-draft-first.jpg) removes only the warning before Save.

### Refresh checks and diagnostics scrolling

- [Stock](egui/dec11-mkmacro-egui-diagnostics-refresh-monitor-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-diagnostics-refresh-monitor-final.jpg) reported unavailable monitor 999 after Refresh checks and selected the owning persisted step. The GPUI tooltip reports `unavailable_screenshot_monitor`. The action was never run.
- Changing Repeat on the witness preserved the other macro's finding and showed the [refresh notice](gpui/dec11-mkmacro-gpui-diagnostics-refresh-stale-final.jpg). Refresh removed the [notice](gpui/dec11-mkmacro-gpui-diagnostics-refresh-cleared-final.jpg) while retaining the draft and the real finding.
- In the 17-finding fixture, the [mouse wheel](gpui/dec11-mkmacro-gpui-diagnostics-scroll-bottom-final.jpg) moves the list independently. Dragging the [thumb](gpui/dec11-mkmacro-gpui-diagnostics-scroll-thumb-final.jpg) returns to the first error. At minimum width the last warning navigates to [physical step 17](gpui/dec11-mkmacro-gpui-diagnostics-scroll-compact-source-final.jpg), with the full message and code in its tooltip.

### Inline severity and canonical action captions

- The macro-wide Error appears above the table of the [owning GPUI macro](gpui/dec11-mkmacro-gpui-inline-diagnostics-macro-first.jpg). The selected nested row carries a [Warning](gpui/dec11-mkmacro-gpui-inline-diagnostics-warning-first.jpg), and hovering it opens the [exact finding and code](gpui/dec11-mkmacro-gpui-inline-diagnostics-tooltip-first.jpg). The [stock selected row](egui/dec11-mkmacro-egui-diagnostics-nested-source-first.jpg) also shows its severity in the Action cell.
- The unavailable monitor diagnostic leads to the saved Capture Screenshot row in [stock](egui/dec11-mkmacro-egui-diagnostics-refresh-monitor-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-inline-diagnostics-monitor-first.jpg). GPUI displays the canonical description and the Error badge. The action remained read-only in GPUI.
- At 660 px with the Outline open, the [compact badge](gpui/dec11-mkmacro-gpui-inline-diagnostics-compact-final.jpg) remains visible as an exclamation point. Clicking it selects physical row 4 and shows the full Warning, message and code on hover.

### Outline and physical source navigation

- The stock [collapsed rail](egui/dec11-mkmacro-egui-outline-folded.jpg) leaves the table visible. The [expanded rail](egui/dec11-mkmacro-egui-outline-default.jpg) includes structural and annotated rows, including bookmarked step 4 while both table ancestors are folded.
- In the fixed-size [stock native window](egui/dec11-mkmacro-egui-outline-native-default.jpg), part of the expanded rail falls outside the client area. The layout comparison records this behavior so the GPUI rail can keep every control reachable.
- The corrected GPUI [default rail](gpui/dec11-mkmacro-gpui-outline-default-final.jpg) uses 32 px row spacing and places the collapse control beside the heading. [Show all steps](gpui/dec11-mkmacro-gpui-outline-all-final.jpg) includes unlabeled delays. Filtering the comment and clicking the [matching result](gpui/dec11-mkmacro-gpui-outline-selected-final.jpg) selects its exact physical row and reopens both ancestors.
- At [660 px](gpui/dec11-mkmacro-gpui-outline-compact-final.jpg), sidebar controls wrap within their column and the table and Outline remain reachable. [Pop Out](gpui/dec11-mkmacro-gpui-outline-native-final.jpg) and [Dock](gpui/dec11-mkmacro-gpui-outline-docked-final.jpg) keep the query, Show all steps and selected row.
- Wheel input scrolls the 36-step Outline independently in [stock](egui/dec11-mkmacro-egui-outline-wheel-bottom.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-outline-wheel-bottom.jpg). GPUI's [thumb](gpui/dec11-mkmacro-gpui-outline-thumb-top.jpg) returns the Outline to the top. Choosing row 36 brings the exact last step into the table in [stock](egui/dec11-mkmacro-egui-outline-row36.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-outline-row36.jpg).

### Step Search Find

- Ctrl+F opens the native blank search in [stock](egui/dec11-mkmacro-egui-find-native-empty-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-find-native-empty-final.jpg). The [stock menu](egui/dec11-mkmacro-egui-find-menu-first.jpg) and [GPUI Edit steps menu](gpui/dec11-mkmacro-gpui-find-edit-menu-final.jpg) both open Find. GPUI [reopens with the retained query](gpui/dec11-mkmacro-gpui-find-menu-opened-final.jpg).
- With query `inner`, Enter selects the first result in [stock](egui/dec11-mkmacro-egui-find-native-enter-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-find-native-enter-final.jpg). Shift+Enter wraps to the third in [stock](egui/dec11-mkmacro-egui-find-native-backward-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-find-native-backward-final.jpg). Clicking the nested result in [stock](egui/dec11-mkmacro-egui-find-native-target-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-find-native-target-final.jpg) keeps Find open and reveals both ancestors. [GPUI Escape](gpui/dec11-mkmacro-gpui-find-escape-source-final.jpg) returns to the selected physical row.
- Dock moves only Find to the launcher in [stock](egui/dec11-mkmacro-egui-find-root-dock-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-find-root-dock-final.jpg). The GPUI [partial query selection](gpui/dec11-mkmacro-gpui-find-query-selection-native-final.jpg) survives [Dock](gpui/dec11-mkmacro-gpui-find-query-selection-root-final.jpg). A populated query also survives [Pop Out](gpui/dec11-mkmacro-gpui-find-populated-popout-final.jpg). Actual [move and resize](gpui/dec11-mkmacro-gpui-find-moved-resized-final.jpg) preserve the query and selected result.
- F3 after Close or Escape advances from row 4 to row 5 in the still-native manager in [stock](egui/dec11-mkmacro-egui-find-closed-f3-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-find-closed-f3-final.jpg).

### Jump to Step and shared Step Search layout

- A blank query lists all seven physical steps at the same 822 by 572 window size in [stock dark](egui/dec11-mkmacro-egui-jump-native-blank-final.jpg) and [GPUI dark](gpui/dec11-mkmacro-gpui-jump-native-blank-final.jpg). [Stock light](egui/dec11-mkmacro-egui-jump-native-light-final.jpg) and [GPUI light](gpui/dec11-mkmacro-gpui-jump-native-light-final.jpg) both retain the black native client below the bordered search panel.
- Clicking result 4 opens both folded ancestors and closes Jump in [stock](egui/dec11-mkmacro-egui-jump-row4-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-jump-row4-final.jpg). Shift+Enter retains the highlighted match and closes in [stock](egui/dec11-mkmacro-egui-jump-highlighted-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-jump-highlighted-final.jpg).
- F3 after Jump selects row 5 using the retained query in [stock](egui/dec11-mkmacro-egui-find-after-jump-f3-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-find-after-jump-f3-final.jpg). Jump Next wraps to row 3 and closes in [stock](egui/dec11-mkmacro-egui-jump-next-wrap-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-jump-next-wrap-final.jpg). Switching the already open native pane to [Find](gpui/dec11-mkmacro-gpui-jump-switched-find-final.jpg) preserves the query and keeps the window open on Enter.
- Ctrl+G opens attached Jump with manager focus in [stock](egui/dec11-mkmacro-egui-jump-attached-shortcut-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-jump-attached-shortcut-final.jpg). GPUI's launcher-focused Ctrl+G still opens [Hash](gpui/dec11-mkmacro-gpui-jump-hash-root-final.jpg).
- The result wheel leaves the manager table unchanged in [stock](egui/dec11-mkmacro-egui-jump-attached-wheel-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-jump-attached-wheel-final.jpg). The GPUI [thumb](gpui/dec11-mkmacro-gpui-jump-attached-thumb-final.jpg) returns to the top. Activating row 36 closes Jump and reveals it in the table in [stock](egui/dec11-mkmacro-egui-jump-attached-row36-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-jump-attached-row36-final.jpg).

### Step Search Replace

- The same folded Text fixture yields three affected fields in [stock](egui/dec11-mkmacro-egui-replace-native-preview-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-replace-native-preview-first.jpg). Find and replacement strings are literal and case-sensitive. The [GPUI attached menu](gpui/dec11-mkmacro-gpui-replace-attached-menu-open-first.jpg) opens after prior focus on the launcher query. [Ctrl+G with a numeric step field focused](gpui/dec11-mkmacro-gpui-jump-numeric-owner-first.jpg) leaves the field in control.
- GPUI Dock retains the active [partial replacement selection](gpui/dec11-mkmacro-gpui-replace-focus-after-dock-first.jpg). Typing replaces the selected characters and [retires the preview](gpui/dec11-mkmacro-gpui-replace-stale-query-first.jpg). Undo, Preview and [Pop Out](gpui/dec11-mkmacro-gpui-replace-popout-preview-first.jpg) restore the exact original candidate for review.
- Replace Current on the Comment reveals physical row 4 in [stock](egui/dec11-mkmacro-egui-replace-current-reveal-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-replace-current-reveal-first.jpg). A new preview shows only Label and Text in [stock](egui/dec11-mkmacro-egui-replace-remaining-preview-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-replace-remaining-preview-first.jpg).
- Both retain the two-field preview through Dock in [stock](egui/dec11-mkmacro-egui-replace-root-two-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-replace-root-two-first.jpg). Replace All closes the child and shows the revised label in the unsaved manager draft in [stock](egui/dec11-mkmacro-egui-replace-all-draft-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-replace-all-draft-first.jpg). Only ordinary Save updates the file, byte-identically in [stock](egui/dec11-mkmacro-egui-replace-saved-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-replace-saved-first.jpg).

- After correction, the paired 822 by 572 native preview in [stock](egui/dec11-mkmacro-egui-replace-native-preview-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-replace-native-preview-final.jpg) shows content-fit cards with aligned Old and New rows. The same layout is available after Dock in [stock](egui/dec11-mkmacro-egui-replace-root-preview-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-replace-root-preview-final.jpg).
- At a much smaller attached size, the [GPUI preview](gpui/dec11-mkmacro-gpui-replace-compact-final.jpg) clips controls. Cancel still [returns to the native manager](gpui/dec11-mkmacro-gpui-replace-compact-cancel-final.jpg). Compact layout acceptance remains open.

### Repeat authoring

- The Logic catalog opens a five-iteration Repeat in [stock](egui/dec11-mkmacro-egui-repeat-default-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-repeat-default-paired.jpg). With no selection, Apply appends and selects both boundaries in [stock](egui/dec11-mkmacro-egui-repeat-append-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-repeat-append-paired.jpg).
- Starting with only Charlie selected, Apply wraps it in [stock](egui/dec11-mkmacro-egui-repeat-wrap-applied-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-repeat-wrap-applied-paired.jpg). Editing the opener changes its label while retaining its bookmark and count. The saved results in [stock](egui/dec11-mkmacro-egui-repeat-opener-saved-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-repeat-opener-saved-paired.jpg) are byte-identical.
- A GPUI draft count of seven survives [Pop Out](gpui/dec11-mkmacro-gpui-repeat-opener-popout-paired.jpg) and [Dock](gpui/dec11-mkmacro-gpui-repeat-opener-dock-paired.jpg). [Cancel](gpui/dec11-mkmacro-gpui-repeat-opener-cancel-paired.jpg) restores the existing count of five. Stock offers an action-cell Edit Repeat command and a disabled End Repeat catalog entry. GPUI currently uses ordinary row Edit and omits that catalog entry.
- After restarting the disposable GPUI profile, the [opener editor](gpui/dec11-mkmacro-gpui-repeat-cold-opener-paired.jpg) reads back count three, the edited label and the bookmark.

### Flat Step Clipboard

- Copy, Cut and Paste appear together in the Edit steps menu in [stock](egui/dec11-mkmacro-egui-step-clipboard-selected-menu-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-step-clipboard-selected-menu-paired.jpg). Copying marked Bravo leaves the source intact. Paste without a selection appends and highlights Bravo in [stock](egui/dec11-mkmacro-egui-step-clipboard-appended-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-step-clipboard-appended-paired.jpg).
- Right-click Cut removes Charlie and selects the next surviving source row in [stock](egui/dec11-mkmacro-egui-step-clipboard-cut-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-step-clipboard-cut-paired.jpg). Pop Out retains that selection in [stock](egui/dec11-mkmacro-egui-step-clipboard-popout-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-step-clipboard-popout-paired.jpg).
- Paste after the selected first row inserts Charlie before Bravo in [stock](egui/dec11-mkmacro-egui-step-clipboard-anchor-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-step-clipboard-anchor-paired.jpg). GPUI used Ctrl+V. Both retained the selection through Dock and saved [stock](egui/dec11-mkmacro-egui-step-clipboard-saved-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-step-clipboard-saved-paired.jpg) byte-identically. A further GPUI Ctrl+X produced a draft that Discard left off disk.

### Repeat marker lifecycle and compact form

- Right-click the inner closer to open Edit Repeat in [stock](egui/dec11-mkmacro-egui-repeat-marker-inner-menu-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-repeat-marker-inner-menu-paired.jpg). Both 642 by 752 forms show the inner opener with count three in [stock](egui/dec11-mkmacro-egui-repeat-marker-inner-form-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-repeat-marker-inner-form-paired.jpg). GPUI pointer Accent and keyboard On error choices survive [Dock](gpui/dec11-mkmacro-gpui-repeat-marker-dock-paired.jpg) and Cancel discards them.
- Unwrap from the inner closer preserves and selects the original body in [stock](egui/dec11-mkmacro-egui-repeat-marker-inner-unwrap-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-repeat-marker-inner-unwrap-paired.jpg). Delete Block from the outer opener retains the trailing Delay in [stock](egui/dec11-mkmacro-egui-repeat-marker-outer-delete-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-repeat-marker-outer-delete-paired.jpg).
- Both catalogs show disabled End Repeat below Repeat in [stock](egui/dec11-mkmacro-egui-repeat-marker-catalog-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-repeat-marker-catalog-paired.jpg). The remaining differences include marker selection when opening the menu, menu command coverage, field colors, and the vertical offset of the editor and catalog controls.

### Compact Replace correction

- The attached GPUI window retains all three footer actions at [334 by 220](gpui/dec11-mkmacro-gpui-replace-compact-corrected.jpg). The body scrolls down to the [third preview card](gpui/dec11-mkmacro-gpui-replace-compact-scroll-corrected.jpg), and [expanding](gpui/dec11-mkmacro-gpui-replace-expanded-corrected.jpg) keeps both terms and all three matches. [Cancel at compact size](gpui/dec11-mkmacro-gpui-replace-compact-cancel-corrected.jpg) returns to the clean native manager. Earlier saved replacement values and the uppercase witness also survived [cold reopen](gpui/dec11-mkmacro-gpui-replace-cold-readback-final.jpg).

### Typed If authoring

- The same 642 by 752 native Action Editor opens with only Add Condition for empty ALL in [stock](egui/dec11-mkmacro-egui-if-default-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-if-default-paired.jpg). Both author numeric `score >= 3` and nested String `NOT(mode = idle)` in [stock](egui/dec11-mkmacro-egui-if-all-not-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-if-all-not-paired.jpg).
- Dock preserves both values in [stock](egui/dec11-mkmacro-egui-if-draft-dock-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-if-draft-dock-paired.jpg). GPUI also retains the partial String selection, directs [typing to that exact range](gpui/dec11-mkmacro-gpui-if-draft-dock-typing-paired.jpg), and takes the restored value and selection back through [Pop Out](gpui/dec11-mkmacro-gpui-if-draft-popout-paired.jpg).
- Apply wraps selected Bravo and selects both markers in [stock](egui/dec11-mkmacro-egui-if-wrap-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-if-wrap-paired.jpg). Both retain the separate Add Action window after the editor rehost. The GPUI manager requires closing that [surviving catalog](gpui/dec11-mkmacro-gpui-if-catalog-still-open-first.jpg) before Save, while stock allows Save with the catalog open.
- [Stock Save](egui/dec11-mkmacro-egui-if-saved-paired.jpg) and [GPUI Save](gpui/dec11-mkmacro-gpui-if-saved-paired.jpg) produce identical bytes. GPUI can add and [remove an exact child of nested ANY](gpui/dec11-mkmacro-gpui-if-any-child-removed-paired.jpg) and Cancel. [Cold restart](gpui/dec11-mkmacro-gpui-if-cold-paired.jpg) reads back both original values.

### Outline menu and structural form spacing

- Show Outline follows Jump to Step and reflects the open rail in [stock](egui/dec11-mkmacro-egui-outline-menu-checked-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-outline-menu-checked-paired.jpg). The selected If markers remain selected. Stock allows toggling without a selected macro, and layout differences remain.
- The corrected 642 by 752 Repeat forms in [stock](egui/dec11-mkmacro-egui-repeat-form-density-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-repeat-form-density-paired.jpg) align the horizontal dividers within one pixel and use the same dark fill for Label and Comment.

### Else insertion and While authoring

- Selecting Bravo enables Else in [stock](egui/dec11-mkmacro-egui-else-catalog-active-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-else-catalog-active-paired.jpg). Both insert Else directly between Bravo and Charlie, select the new marker, and preserve the two existing branch rows in [stock](egui/dec11-mkmacro-egui-else-between-rows-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-else-between-rows-paired.jpg). Ordinary Save produces identical bytes in [stock](egui/dec11-mkmacro-egui-else-saved-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-else-saved-paired.jpg).
- Searching While shows Mouse Drag, While and disabled End While in [stock](egui/dec11-mkmacro-egui-while-catalog-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-while-catalog-paired.jpg). Both author `score < 3` in [stock](egui/dec11-mkmacro-egui-while-number-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-while-number-paired.jpg), retain the condition through Dock and Pop Out, wrap Bravo, and select both markers. [Stock Save](egui/dec11-mkmacro-egui-while-saved-paired.jpg) and [GPUI Save](gpui/dec11-mkmacro-gpui-while-saved-paired.jpg) produce identical bytes.
- Edit While on End While opens the exact opener in [stock](egui/dec11-mkmacro-egui-while-closer-edit-paired.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-while-closer-edit-paired.jpg). Cancel leaves the saved fixture unchanged. The loop was never run.

### Native Add Action independence

- The paired While Apply keeps the native catalog open and the manager usable. GPUI Save runs successfully with that catalog still present. The same catalog window survives manager [Dock](gpui/dec11-mkmacro-gpui-manager-native-catalog-dock-paired.jpg) and [Pop Out](gpui/dec11-mkmacro-gpui-manager-native-catalog-popout-paired.jpg), matching stock's independent [Dock](egui/dec11-mkmacro-egui-manager-native-catalog-dock-reference.jpg) and [Pop Out](egui/dec11-mkmacro-egui-manager-native-catalog-popout-reference.jpg).
- An initial GPUI [clean offer](gpui/dec11-mkmacro-gpui-manager-native-catalog-clean-offer-first.jpg) became [stale after host transfer](gpui/dec11-mkmacro-gpui-manager-native-catalog-clean-transfer-first.jpg), without intervening Save or Refresh. GPUI also gave a stale banner after its own Else Save. Stock only showed the [stale notice](egui/dec11-mkmacro-egui-manager-native-catalog-stale-reference.jpg) after changing the selected macro. The final correction rechecks these paths.

- After correction, [GPUI Save and Refresh](gpui/dec11-mkmacro-gpui-manager-native-catalog-refresh-final.jpg) leave the live catalog current. The duplicate Else control is disabled in [stock](egui/dec11-mkmacro-egui-else-catalog-refusal-paired.jpg) and [corrected GPUI](gpui/dec11-mkmacro-gpui-else-catalog-refusal-final.jpg). Searching Delay immediately afterward gives a [valid GPUI offer](gpui/dec11-mkmacro-gpui-manager-native-catalog-after-own-save-final.jpg). Selecting a different macro still shows the checked stale notice in [stock](egui/dec11-mkmacro-egui-manager-native-catalog-stale-reference.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-manager-native-catalog-stale-final.jpg).
- The final artifact retains the same native catalog window through both Manager transfers in [stock](egui/dec11-mkmacro-egui-manager-native-catalog-clean-transfer-final.jpg) and [GPUI](gpui/dec11-mkmacro-gpui-manager-native-catalog-clean-transfer-final.jpg). Clicking Delay afterward opens the [GPUI editor](gpui/dec11-mkmacro-gpui-manager-native-catalog-fresh-editor-final.jpg). [Stock refuses that retained offer](egui/dec11-mkmacro-egui-manager-native-catalog-transfer-refusal-final.jpg) until the catalog is reopened. That click result remains a parity difference.
- The cold GPUI table shows the complete [While caption and compact warning](gpui/dec11-mkmacro-gpui-while-caption-final.jpg) at the matched 922 by 652 size. Clicking the warning [selects its exact opener](gpui/dec11-mkmacro-gpui-while-warning-reveal-final.jpg).

## If marker Unwrap

| State | egui | GPUI |
| --- | --- | --- |
| Else context menu | [Capture](egui/if-marker-else-menu.jpg) | [Capture](gpui/if-marker-else-menu.jpg) |
| Two-branch confirmation | [Capture](egui/if-marker-confirm.jpg) | [Corrected capture](gpui/if-marker-confirm.jpg) |
| Two branches preserved | [Capture](egui/if-marker-applied.jpg) | [Capture](gpui/if-marker-applied.jpg) |
| Immediate single-branch Unwrap | [Capture](egui/if-marker-no-else.jpg) | [Capture](gpui/if-marker-no-else.jpg) |

Both confirmations occupy the same centered 340 × 166 area, and the corrected GPUI warning fits on two amber lines. The title strip, footer, remaining context-menu rows, and surrounding manager density still differ. [Test and replay receipt](../../../VALIDATION_LOG.md#mkmacro-if-marker-unwrap)

## Catalog after manager rehost

| State | egui | GPUI |
| --- | --- | --- |
| Retained Delay before click | [Capture](egui/catalog-rehost-ready.jpg) | [Capture](gpui/catalog-rehost-ready.jpg) |
| Stale offer refused | [Capture](egui/catalog-rehost-refused.jpg) | [Capture](gpui/catalog-rehost-refused.jpg) |
| Fresh Delay editor after reopening Catalog | [Capture](egui/catalog-rehost-reopened.jpg) | [Capture](gpui/catalog-rehost-reopened.jpg) |

The 522 × 612 Catalog windows both show the red refusal above Search. GPUI's taller controls and larger gaps extend the error state below stock. The backdrop, Close footer and reopened editor layout remain open. [Test and replay receipt](../../../VALIDATION_LOG.md#mkmacro-retained-catalog-after-manager-rehost)

## If marker context-menu actions

| State | egui | GPUI |
| --- | --- | --- |
| Else context menu | [Capture](egui/if-context-else.jpg) | [Capture](gpui/if-context-else.jpg) |
| Else collapsed to owning If | [Capture](egui/if-context-collapsed.jpg) | [Capture](gpui/if-context-collapsed.jpg) |
| End If breakpoint | [Capture](egui/if-context-breakpoint.jpg) | [Capture](gpui/if-context-breakpoint.jpg) |
| Exact Else annotations | [Capture](egui/if-context-annotations.jpg) | [Capture](gpui/if-context-annotations.jpg) |
| Both branches duplicated from Else | [Capture](egui/if-context-duplicate.jpg) | [Capture](gpui/if-context-duplicate.jpg) |

The If, Else and End If menus had the same 14 commands and separators. The stock Else popup measured approximately 162 × 487 pixels and the GPUI popup 171 × 424. GPUI clamps its top-left anchored menu inside the window. Stock centers the menu vertically at the pointer before clamping. The popup density, anchor, dimming and surrounding editor chrome remain open. [Test and replay receipt](../../../VALIDATION_LOG.md#mkmacro-if-marker-context-menu-actions)

## If marker Run and Debug From preflight

| State | egui | GPUI |
| --- | --- | --- |
| Dirty End If marker menu | [Stock](egui/if-preflight-menu.jpg) | [First candidate](gpui/if-preflight-menu.jpg) |
| Run From after autosave | [Stock](egui/if-preflight-run-refused.jpg) | [First candidate](gpui/if-preflight-run-refused.jpg) |
| Debug From after autosave | [Stock](egui/if-preflight-debug-refused.jpg) | [First candidate](gpui/if-preflight-debug-refused.jpg) |
| Disabled macro with an unsaved breakpoint | [Stock](egui/if-preflight-disabled.jpg) | [Final candidate](gpui/if-preflight-disabled.jpg) |

The final GPUI menu measures about 162 × 493 pixels compared with stock at about 162 × 487. Windows exposed the custom rows as named menu items. The shared menu host still uses its fixed anchor and leaves the surroundings undimmed. [Final GPUI menu](gpui/if-preflight-final-menu.jpg) · [Test and replay receipt](../../../VALIDATION_LOG.md#mkmacro-if-marker-run-and-debug-from-preflight)

## Retained structural marker popup

| State | egui | GPUI |
| --- | --- | --- |
| Mid-row pointer and dimmed manager | [Capture](egui/if-host-mid.jpg) | [Capture](gpui/if-host-mid.jpg) |
| Outside click dismissed without changing selection | [Capture](egui/if-host-outside.jpg) | [Capture](gpui/if-host-outside.jpg) |
| Copy from Else and Paste after the complete If | [Capture](egui/if-host-pasted.jpg) | [Capture](gpui/if-host-pasted.jpg) |
| Popup above the pointer near the lower edge | [Capture](egui/if-host-above.jpg) | [Capture](gpui/if-host-above.jpg) |
| Owning condition editor opened from End If | [Capture](egui/if-host-editor.jpg) | [Capture](gpui/if-host-editor.jpg) |

Both 922 × 652 managers centered a tall menu along the pointer when it fit at the side and placed the menu immediately above the pointer at the lower marker. The marker table starts at different heights, so the equivalent row clicks have different window coordinates. Backdrop dimming is scoped to the content. Escape closes the clean manager and preserves a dirty GPUI draft behind its checked prompt. GPUI Down and Enter activated the named condition action. Stock Down showed no visible highlight during the same probe. [Dirty close prompt](gpui/if-host-escape-dirty.jpg) · [Test and replay receipt](../../../VALIDATION_LOG.md#mkmacro-retained-structural-marker-popup)

## Insert Above and Below on Else

| State | egui | GPUI |
| --- | --- | --- |
| Default Delay inserted above Else | [Capture](egui/if-insert-above.jpg) | [Capture](gpui/if-insert-above.jpg) |
| Default Delay inserted below Else | [Capture](egui/if-insert-below.jpg) | [Capture](gpui/if-insert-below.jpg) |

Both frontends kept Else selected and inserted a fixed 1000 ms Delay on each side. [Replay receipt](../../../VALIDATION_LOG.md#mkmacro-if-marker-insertions)

## Cut and restore an If block from Else

| State | egui | GPUI |
| --- | --- | --- |
| Cut keeps the outside witness selected | [Capture](egui/if-cut.jpg) | [Capture](gpui/if-cut.jpg) |
| Paste after Alpha restores and selects all seven block rows | [Capture](egui/if-cut-paste.jpg) | [Capture](gpui/if-cut-paste.jpg) |

Stock retains the Diagnostics count in the immediate post-Cut draft while GPUI removes the section. [Replay receipt](../../../VALIDATION_LOG.md#mkmacro-if-marker-cut-and-restore)

| Diagnostics follow-up | egui | GPUI |
| --- | --- | --- |
| Settled after Cut | [Capture](egui/if-cut-settled.jpg) | [Capture](gpui/if-cut-settled.jpg) |
| After Refresh checks | [Capture](egui/if-cut-refresh.jpg) | [Capture](gpui/if-cut-refresh.jpg) |

On the next pointer interaction, stock removed the Diagnostics count while keeping the stale-check hint, matching the settled GPUI draft. Refresh checks removed the hint in both modes while preserving the dirty draft and exact selection.

## Live Runtime Inspector reference

Stock shows a [Debug menu](egui/debug-menu.jpg), opens the inspector at the [breakpoint pause](egui/debug-paused.jpg), and shows [score Number 42](egui/debug-paused-vars.jpg) beneath the scrollable summary. Resume produces a [retained completion](egui/debug-retained.jpg). A subsequent [Normal Run](egui/debug-normal.jpg) clears that snapshot and collapses the inspector. The [GPUI baseline](gpui/debug-baseline.jpg) shows only No Debug Data and lacks the toolbar Debug action. [Replay receipt](../../../VALIDATION_LOG.md#mkmacro-live-runtime-inspector-stock-reference)

### Checked Debug Run paired replay

| State | egui | GPUI |
| --- | --- | --- |
| Debug menu | [Capture](egui/debug-menu.jpg) | [Capture](gpui/debug-menu.jpg) |
| Breakpoint and score | [Capture](egui/debug-paused-vars.jpg) | [Capture](gpui/debug-paused.jpg) |
| Retained completion | [Capture](egui/debug-retained.jpg) | [Capture](gpui/debug-retained.jpg) |
| Normal reset | [Capture](egui/debug-normal.jpg) | [Capture](gpui/debug-normal.jpg) |

GPUI retained the completed snapshot through [Dock](gpui/debug-docked.jpg) and [Pop Out](gpui/debug-rehost.jpg). The stock layout, variable table headings and alignment, pre-execution callout, step indicators and full toolbar still differ. Debug From Here and Debug Selected remain open. [Replay receipt](../../../VALIDATION_LOG.md#mkmacro-checked-live-debug-scoped-tests)

### Targeted Debug stock reference

Selecting the Delay row enables [both targeted commands](egui/debug-targeted-menu.jpg). [From Here](egui/debug-targeted-from.jpg) and [Selected](egui/debug-targeted-selected.jpg) each pause on authored step #2, the first step of the filtered plan. The earlier Set Variable does not execute. [Selected completion](egui/debug-targeted-selected-completed.jpg) retains no score. [Replay receipt](../../../VALIDATION_LOG.md#mkmacro-targeted-debug-stock-reference)

The four-step fixture distinguishes the ignored earlier breakpoint from the final one. On the same stable artifact, [stock From Here](egui/debug-targeted-suffix.jpg) ran authored rows 3–4, paused at plan step 2/2 and showed score 42. The [GPUI baseline](gpui/debug-targeted-baseline.jpg) left both targeted commands disabled with the same authored row selected.

The separate dirty fixture began with both steps enabled. Disabling Set Variable left the [draft unsaved](egui/debug-targeted-dirty.jpg). [Row-context Debug From Here](egui/debug-targeted-dirty-menu.jpg) on Delay saved that edit and [paused at authored step 2](egui/debug-targeted-dirty-paused.jpg) before executing it.

### Targeted Debug and inspector reconciliation

| State | egui | GPUI |
| --- | --- | --- |
| Dirty row-context menu | [Capture](egui/debug-targeted-dirty-menu.jpg) | [Capture](gpui/debug-targeted-dirty-menu.jpg) |
| Autosaved draft paused on Delay | [Capture](egui/debug-targeted-dirty-paused.jpg) | [Capture](gpui/debug-targeted-dirty-paused.jpg) |
| From Here on the four-step fixture | [Capture](egui/debug-targeted-suffix.jpg) | [Final variables](gpui/debug-targeted-final-vars.jpg) |

The GPUI toolbar [enables both target commands](gpui/debug-targeted-menu.jpg) for the selected row. [Debug Selected](gpui/debug-targeted-selected.jpg) pauses on only the chosen breakpoint. The [unsaved GPUI draft](gpui/debug-targeted-dirty.jpg) becomes a [retained completion](gpui/debug-targeted-dirty-completed.jpg) with the same saved bytes as stock. The [structured marker refusal](gpui/debug-targeted-structured-refused.jpg) remains visible. The first candidate showed a [clipped type](gpui/debug-targeted-suffix-vars.jpg) at the [correct breakpoint](gpui/debug-targeted-suffix.jpg). The final candidate shows complete types with [both groups open](gpui/debug-targeted-final-builtin.jpg), and retains them [after Resume](gpui/debug-targeted-final-retained.jpg). Toolbar density, pause ordinal text and row status icons remain different. [Replay receipt](../../../VALIDATION_LOG.md#mkmacro-targeted-debug-stock-reference)

## Recording controls reference

The stock manager exposes Record and Record Options below the main toolbar. [Record Options](egui/record-options-reference.jpg) opens groups for Keyboard, Input, Mouse Movement, Timing, Window Context, Smart Cleanup, Recorder Hotkeys and Advanced. The [GPUI baseline](gpui/record-options-baseline.jpg) has no recording controls in that position. This replay inspected the entry and menu without starting capture. [Replay receipt](../../../VALIDATION_LOG.md#mkmacro-recording-controls-stock-reference)

## Retained Recording Review

| State | egui | GPUI |
| --- | --- | --- |
| First native review, 401 ms proposal | [Capture](egui/recording-review-first.jpg) | [Capture](gpui/recording-review-first.jpg) |
| Literal view | [Capture](egui/recording-review-literal.jpg) | [Capture](gpui/recording-review-literal.jpg) |
| Cleaned view | [Capture](egui/recording-review-cleaned.jpg) | [Capture](gpui/recording-review-cleaned.jpg) |
| Second review, 602 ms proposal | [Capture](egui/recording-review-second.jpg) | [Capture](gpui/recording-review-second.jpg) |
| Reopened after Dock | [Capture](egui/recording-review-revealed.jpg) | [Capture](gpui/recording-review-revealed.jpg) |
| Manager after final native title Close | [Capture](egui/recording-review-exhausted.jpg) | [Capture](gpui/recording-review-exhausted.jpg) |

GPUI initially revealed the review in the [launcher host](gpui/recording-review-root-reveal.jpg) and then used Pop Out for the matched native capture. Stock opened native directly from the native Manager. GPUI footer Cancel advances the queue and leaves an [empty shell](gpui/recording-review-empty-footer.jpg) on final Cancel. Its checked Close then retires the shell. Stock retires the shell immediately. Placement, action-control position, compact typography and exact title stay open, along with checked Apply and trial playback. [Replay receipt](../../../VALIDATION_LOG.md#mkmacro-retained-recording-review-qa-replay)

### Stock Recording Review Apply reference

Apply on the unanchored 401 ms proposal [adds the fourth draft row](egui/recording-review-applied-visible.jpg). One [Undo Recording Insert](egui/recording-review-undone.jpg) removes that row, and one [Redo](egui/recording-review-redone.jpg) restores it. Only explicit [Save](egui/recording-review-saved.jpg) writes the resulting document. The second queued proposal is cancelled independently. [Replay receipt](../../../VALIDATION_LOG.md#mkmacro-recording-review-apply-stock-reference)

### Recording Review minimum-size reference

Both native windows reached 322 × 272 through Windows keyboard resize. [Stock](egui/recording-review-compact.jpg) kept the view tabs and wrapped Cancel onto its own footer row. [GPUI before reconciliation](gpui/recording-review-compact-baseline.jpg) pinned edit controls in four lines, obscured the view tabs and clipped Cancel. The stock compact Cancel advanced to the second proposal. [Replay receipt](../../../VALIDATION_LOG.md#mkmacro-recording-review-minimum-native-size-reference)

### Stock fixed-anchor Apply reference

Apply inserted the 401 ms proposal after the captured second row even with no selected macro. The [applied draft](egui/recording-review-anchor-applied.jpg), [Undo](egui/recording-review-anchor-undone.jpg) and [Redo](egui/recording-review-anchor-redone.jpg) left the store alone until [explicit Save](egui/recording-review-anchor-saved.jpg). [Replay receipt](../../../VALIDATION_LOG.md#mkmacro-fixed-anchor-stock-replay)

The [corrected GPUI compact layout](gpui/recording-review-compact-corrected.jpg) shows all three tabs and wraps Cancel fully onto its own row. Cancel [advanced to review #2](gpui/recording-review-compact-second.jpg), then [retired the final native shell](gpui/recording-review-compact-exhausted.jpg) directly.

The GPUI launcher-attached title Close also [advanced to the next review](gpui/recording-review-attached-second.jpg) and then [removed the exhausted pane](gpui/recording-review-attached-exhausted.jpg) without closing the launcher or the native Manager.

## Delete an If block from Else

| State | egui | GPUI |
| --- | --- | --- |
| Else context menu | [Capture](g19-if-delete-egui-menu.jpg) | [Capture](g19-if-delete-gpui-menu.jpg) |
| Dirty draft with the outside witness selected | [Capture](g19-if-delete-egui-result.jpg) | [Capture](g19-if-delete-gpui-result.jpg) |

[Replay receipt](../../../VALIDATION_LOG.md#mkmacro-if-marker-delete-block)

## Paired fixed-anchor Apply and history

| State | egui | GPUI |
| --- | --- | --- |
| Second queued review after Apply | [Capture](g19-apply-egui-second.jpg) | [Capture](g19-apply-gpui-second.jpg) |
| Undo after cancelling the second review | [Capture](g19-apply-egui-undo.jpg) | [Capture](g19-apply-gpui-undo.jpg) |
| Redo before explicit Save | [Capture](g19-apply-egui-redo.jpg) | [Capture](g19-apply-gpui-redo.jpg) |

[Replay receipt](../../../VALIDATION_LOG.md#mkmacro-paired-fixed-anchor-apply-and-history)

## Retarget a review after deleting its macro

| State | egui | GPUI |
| --- | --- | --- |
| Missing original target, Apply disabled | [Capture](g19-lifetime-egui-stale.jpg) | [Capture](g19-lifetime-gpui-stale.jpg) |
| Explicit retarget, Apply enabled | [Capture](g19-lifetime-egui-retarget.jpg) | [Capture](g19-lifetime-gpui-retarget.jpg) |
| Applied draft with the new row selected | [Capture](g19-lifetime-egui-applied.jpg) | [Capture](g19-lifetime-gpui-applied.jpg) |

[Replay receipt](../../../VALIDATION_LOG.md#mkmacro-recording-target-lifetime-and-retarget)

## Automatic Review opening, Dock, and anchor recovery

| State | egui | GPUI |
| --- | --- | --- |
| Automatic native Review 1 | [Capture](g19-auto-final-stock-open.jpg) | [Capture](g19-auto-final-gpui-open.jpg) |
| Review docked in launcher | [Capture](g19-auto-final-stock-docked.jpg) | [Capture](g19-auto-final-gpui-docked.jpg) |
| Same review popped out | [Capture](g19-auto-final-stock-popout.jpg) | [Capture](g19-auto-final-gpui-popout.jpg) |
| Missing anchor with Apply disabled | [Capture](g19-auto-final-stock-anchor.jpg) | [Capture](g19-auto-final-gpui-anchor.jpg) |
| Explicit Append applied and selected | [Capture](g19-auto-final-stock-applied.jpg) | [Capture](g19-auto-final-gpui-applied.jpg) |

[Replay receipt](../../../VALIDATION_LOG.md#mkmacro-automatic-review-dock-and-anchor-recovery)

## Recording Review trial playback

| State | egui | GPUI |
| --- | --- | --- |
| Play All active | [Capture](g19-trial-egui-playing.jpg) | [Capture](g19-trial-gpui-playing.jpg) |
| Play All completed | [Capture](g19-trial-egui-finished.jpg) | [Capture](g19-trial-gpui-finished.jpg) |
| Selected range stopped | [Capture](g19-trial-egui-stopped.jpg) | [Capture](g19-trial-gpui-stopped.jpg) |
| Preview active after Dock | [Capture](g19-trial-egui-docked.jpg) | [Capture](g19-trial-gpui-docked.jpg) |
| Review 2 completed after active Close | [Capture](g19-trial-egui-fifo-played.jpg) | [Capture](g19-trial-gpui-fifo-played.jpg) |
| Review 2 active after Apply during Review 1 | [Capture](g19-trial-egui-after-apply.jpg) | [Capture](g19-trial-gpui-after-apply.jpg) |

[Replay receipt](../../../VALIDATION_LOG.md#mkmacro-recording-review-trial-playback)

## Shared playback and recorder ownership

- [GPUI preview active](g19-owned-pair-gpui-playing.jpg) and [completed](g19-owned-pair-gpui-completed.jpg)
- [Restart blocked while playback is active](g19-owned-pair-gpui-restart-block.jpg)
- [Restart confirmation after the Review queue closes](g19-owned-pair-gpui-confirm.jpg)
- [egui fallback after restart](g19-owned-pair-egui-handoff.jpg) and [stock preview active](g19-owned-pair-egui-playing.jpg)

[Replay receipt](../../../VALIDATION_LOG.md#mkmacro-owned-playback-recorder-and-checked-exit)

## Live recording controls

| State | egui | GPUI |
| --- | --- | --- |
| Recording | [Capture](g19-live-egui-recording.jpg) | [Capture](g19-live-gpui-recording.jpg) |
| Paused | [Capture](g19-live-egui-paused.jpg) | [Capture](g19-live-gpui-paused.jpg) |
| Automatic Review | [Capture](g19-live-egui-review.jpg) | [Capture](g19-live-gpui-review.jpg) |
| Applied with unsaved edits | [Capture](g19-live-egui-applied.jpg) | [Capture](g19-live-gpui-applied.jpg) |

[Replay receipt](../../../VALIDATION_LOG.md#mkmacro-live-recording-controls)

## Live Marker and Annotate

| State | egui | GPUI |
| --- | --- | --- |
| Recording strip | [Capture](g19-notes-egui-recording.jpg) | [Capture](g19-notes-gpui-recording.jpg) |
| Manual pause | [Capture](g19-notes-egui-paused.jpg) | [Capture](g19-notes-gpui-paused.jpg) |
| Typed note in native child | [Capture](g19-notes-egui-native.jpg) | [Capture](g19-notes-gpui-native.jpg) |
| Same note attached to the launcher | [Capture](g19-notes-egui-docked.jpg) | [Capture](g19-notes-gpui-docked.jpg) |
| Review with the ordered notes | [Capture](g19-notes-egui-review.jpg) | [Capture](g19-notes-gpui-review.jpg) |

The [attached GPUI Manager and annotation](g19-notes-gpui-attached-modal.jpg) show the disabled authoring controls and enabled Stop in the same host. [Replay receipt](../../../VALIDATION_LOG.md#mkmacro-marker-and-annotate-paired-replay)

## Record Options and Review comparison

| State | egui | GPUI |
| --- | --- | --- |
| Collapsed Record Options | [Capture](g19-options-egui-collapsed.jpg) | [Capture](g19-options-gpui-collapsed.jpg) |
| Disabled options during recording | [Capture](g19-options-egui-disabled.jpg) | [Capture](g19-options-gpui-disabled.jpg) |
| Review at 782 × 652 | [Capture](g19-options-egui-review.jpg) | [Capture](g19-options-gpui-review.jpg) |
| Review at 322 × 272 | [Capture](g19-options-egui-review-compact.jpg) | [Capture](g19-options-gpui-review-compact.jpg) |

The replay verified persisted options and compact Review behavior. These captures preserve the identified placement, clipping and density differences for the presentation correction. [Replay receipt](../../../VALIDATION_LOG.md#mkmacro-record-options-and-review-behavior)

The follow-up shows [complete compact Options labels](g19-options-gpui-collapsed-final.jpg), [compact Keyboard-only expansion](g19-options-gpui-keyboard-refined.jpg), the [left-aligned native Review](g19-options-gpui-review-refined.jpg), and [wrapped Cancel at 322 × 272](g19-options-gpui-review-compact-refined.jpg). [Follow-up receipt](../../../VALIDATION_LOG.md#refined-options-and-review-layout-follow-up)

## Recorder shortcut conflict

The stock [reference](g19-shortcuts-egui-conflict-reference.jpg) established the duplicate-binding authoring path. The [same-artifact stock](g19-shortcuts-egui-conflict.jpg) and [GPUI](g19-shortcuts-gpui-conflict.jpg) captures show the saved duplicate F9 and Clear action. Both frontends saved the same bytes after Clear and after authoring distinct bindings. [Replay receipt](../../../VALIDATION_LOG.md#mkmacro-recorder-shortcut-paired-authoring)


## Review Action Editor rehost

Both Windows frontends ran the same locked launcher (SHA-256 `F0BE81D126BCBD32060C91A78D6779C12DC254E1B5F48CAFCA01A2DF83D5849C`) at 1516 × 937 with the guarded three-Delay proposal. The native Action Editor changed the middle Delay from 2200 to 1666 ms. Dock moved the editor into its own 640 × 720 frame on the original root while the native Review and Manager survived. Pop Out retained 1666 ms. GPUI also docked Review independently, reopened the remembered native child and docked the child above Review. The attached editor title Close discarded a separate 1333 ms draft and retained the 1666 ms proposal. Both editor Apply and subsequent Review Apply left the original store at `B73BBBCEDB0D12105F9E76B4C32A515C2CE6957F171A3747B80CD2F8574520CB`. Explicit Manager Save produced byte-identical stores at `C2C3D9B167BEB1D660B06A34031111BF8F26EA94BABE02B719900A42FEE6594F`. Both disposable launchers retired.

GPUI retained the marked Duration field through the rehosts. Its attached frame sits lower in the root than stock, the title chrome differs, and Accent and On error still use different controls. Failed-transfer recovery is covered by the scoped tests. Native failure injection and exact caret replay remain open.

[Stock Dock](g19-review-rehost-egui-docked.jpg) · [GPUI Dock](g19-review-rehost-gpui-docked.jpg) · [Stock Pop Out](g19-review-rehost-egui-native.jpg) · [GPUI Pop Out](g19-review-rehost-gpui-native.jpg) · [GPUI stacked with Review](g19-review-rehost-gpui-stacked.jpg)


## Recorded wheel and button edit

The same locked Windows launcher (SHA-256 `E98F3089263BF1212F1A91F6A6A7525573E97845EA073C94107CB78656D9BC92`) recorded two wheel directions and both stationary button edges in an owned fixture. Both valid captures produced eight raw events and the same four proposals. An initial GPUI capture was empty because the interaction preceded activation of the recording hook. It was cancelled and repeated after the active recorder status. Both frontends changed Vertical Up +120 to Horizontal Left −120, and separately changed Mouse Down and Mouse Up from Left to Right. The first Vertical Down −120 row stayed intact. Stock Undo and Redo restored and reapplied the wheel change. GPUI Undo and Redo restored and reapplied the Mouse Up change. Review Apply left the original store at SHA-256 `FBCA355AC893427D17707F5A5B75F9151401C1FA9B349CC428DFAFADFE6CE2EA`. Explicit Manager Save produced the same `1DC500AFC94DA0888B006483F1D603F088F22BBE61B7869274A619542822ECCC` store bytes in both modes. The four recorded steps were never played. Both launchers and owned fixtures retired.

Stock uses direction radio controls and a compact Notches control. GPUI uses direction buttons and a labeled field. Both show the same directions and five button choices. Preview playback of mouse actions and coordinate-based action editing remain open.

[Stock wheel](g19-review-mouse-egui-wheel.jpg) · [GPUI wheel](g19-review-mouse-gpui-wheel.jpg) · [Stock menu](g19-review-mouse-egui-button.jpg) · [GPUI menu](g19-review-mouse-gpui-button.jpg) · [Stock proposals](g19-review-mouse-egui-proposal.jpg) · [GPUI proposals](g19-review-mouse-gpui-proposal.jpg)

## Structured step context stock baseline

Attached stock captures show the nested Delay context menu, Action Editor annotation, fold and unfold, trailing breakpoint and disable, and explicit Save. [Replay](../../../VALIDATION_LOG.md#g19-p108-mkmacro-structured-step-context-stock-baseline)

[initial](egui/structured-initial.jpg), [menu](egui/structured-menu.jpg), [editor](egui/structured-editor.jpg), [applied](egui/structured-applied.jpg), [fold](egui/structured-fold.jpg), [unfold](egui/structured-unfold.jpg), [break](egui/structured-break.jpg), [disabled](egui/structured-disabled.jpg), [saved](egui/structured-saved.jpg)

### GPUI structured step context

[initial](gpui/structured-initial.jpg), [menu](gpui/structured-menu.jpg), [editor](gpui/structured-editor.jpg), [applied](gpui/structured-applied.jpg), [fold](gpui/structured-fold.jpg), [unfold](gpui/structured-unfold.jpg), [break](gpui/structured-break.jpg), [disabled](gpui/structured-disabled.jpg), [saved](gpui/structured-saved.jpg)

## Structured row mutations stock baseline

Stock attached captures show exact ordinary-row inserts, moves, internal step clipboard and mutations through fold and Save. [Replay](../../../VALIDATION_LOG.md#g19-p108-mkmacro-structured-row-mutations-stock-baseline)

[menu](egui/mutate-menu.jpg), [above](egui/mutate-above.jpg), [below](egui/mutate-below.jpg), [up](egui/mutate-up.jpg), [down](egui/mutate-down.jpg), [copy](egui/mutate-copy.jpg), [paste](egui/mutate-paste.jpg), [cut](egui/mutate-cut.jpg), [reinsert](egui/mutate-reinsert.jpg), [duplicate](egui/mutate-duplicate.jpg), [delete](egui/mutate-delete.jpg), [fold](egui/mutate-fold.jpg), [unfold](egui/mutate-unfold.jpg), [saved](egui/mutate-saved.jpg)

### GPUI structured row mutations

[menu](gpui/mutate-menu.jpg), [above](gpui/mutate-above.jpg), [below](gpui/mutate-below.jpg), [up](gpui/mutate-up.jpg), [down](gpui/mutate-down.jpg), [copy](gpui/mutate-copy.jpg), [paste](gpui/mutate-paste.jpg), [cut](gpui/mutate-cut.jpg), [reinsert](gpui/mutate-reinsert.jpg), [duplicate](gpui/mutate-duplicate.jpg), [delete](gpui/mutate-delete.jpg), [fold](gpui/mutate-fold.jpg), [unfold](gpui/mutate-unfold.jpg), [saved](gpui/mutate-saved.jpg)

## Structured step width stock baseline

Stock captures show full captions, warning and structural marker rows at the default attached and native sizes, with fold, restore and Dock. [Replay](../../../VALIDATION_LOG.md#g19-p108-mkmacro-structured-step-width-stock-baseline)

- [Attached](egui/width-attached.jpg), [Pop Out](egui/width-pop.jpg), [fold](egui/width-fold.jpg), [restored](egui/width-restored.jpg), [Dock](egui/width-dock.jpg)

### GPUI structured step width

- [Attached](gpui/width-attached.jpg), [Pop Out](gpui/width-pop.jpg), [fold](gpui/width-fold.jpg), [restored](gpui/width-restored.jpg), [Dock](gpui/width-dock.jpg)

## Ordinary Delay debug stock baseline

Stock attached captures show the ordinary row menu, This Step pause and completion, and From Here at both breakpoints and completion. [Replay](../../../VALIDATION_LOG.md#g19-p108-mkmacro-ordinary-delay-debug-stock-baseline)

- [Menu](egui/debug-row-menu.jpg), [This Step pause](egui/debug-row-one.jpg), [This Step completion](egui/debug-row-done.jpg)
- [From Here pause](egui/debug-row-from.jpg), [next breakpoint](egui/debug-row-next.jpg), [completion](egui/debug-row-finish.jpg)

### GPUI ordinary Delay debug

- [Menu](gpui/debug-row-menu.jpg), [This Step pause](gpui/debug-row-one.jpg), [This Step completion](gpui/debug-row-done.jpg)
- [From Here pause](gpui/debug-row-from.jpg), [next breakpoint](gpui/debug-row-next.jpg), [completion](gpui/debug-row-finish.jpg)

## Normal subset Run stock baseline

Stock attached captures show toolbar and context Run subsets proceeding without pauses, and Debug From Here pausing on both enabled breakpoints. [Replay](../../../VALIDATION_LOG.md#g19-p108-mkmacro-normal-subset-run-stock-baseline)

[initial](egui/run-row-initial.jpg), [selected](egui/run-row-selected.jpg), [single](egui/run-row-single.jpg), [success](egui/run-row-success.jpg), [from](egui/run-row-from.jpg), [finish](egui/run-row-finish.jpg), [menu](egui/run-row-menu.jpg), [this](egui/run-row-this.jpg), [suffix](egui/run-row-suffix.jpg), [second](egui/run-row-second.jpg), [pause](egui/run-row-pause.jpg), [pause2](egui/run-row-pause2.jpg), [done](egui/run-row-done.jpg)

### GPUI normal subset Run

[initial](gpui/run-row-initial.jpg), [selected](gpui/run-row-selected.jpg), [single](gpui/run-row-single.jpg), [success](gpui/run-row-success.jpg), [from](gpui/run-row-from.jpg), [finish](gpui/run-row-finish.jpg), [menu](gpui/run-row-menu.jpg), [this](gpui/run-row-this.jpg), [suffix](gpui/run-row-suffix.jpg), [second](gpui/run-row-second.jpg), [pause](gpui/run-row-pause.jpg), [pause2](gpui/run-row-pause2.jpg), [done](gpui/run-row-done.jpg)

## Mixed variable and Delay subsets stock baseline

Stock attached captures show a selected Set Variable, the full three-step suffix and two-step Delay suffix, and the two unread-variable diagnostics. [Replay](../../../VALIDATION_LOG.md#g19-p108-mkmacro-mixed-variable-and-delay-subsets-stock-baseline)

[start](egui/variables-start.jpg), [selected](egui/variables-selected.jpg), [from](egui/variables-from.jpg), [done](egui/variables-done.jpg), [suffix](egui/variables-suffix.jpg), [finish](egui/variables-finish.jpg), [diagnostics](egui/variables-diagnostics.jpg)

### GPUI mixed variable and Delay subsets

[start](gpui/variables-start.jpg), [selected](gpui/variables-selected.jpg), [from](gpui/variables-from.jpg), [done](gpui/variables-done.jpg), [suffix](gpui/variables-suffix.jpg), [finish](gpui/variables-finish.jpg), [diagnostics](gpui/variables-diagnostics.jpg), [dirty](gpui/variables-dirty.jpg), [negative](gpui/variables-negative.jpg)
