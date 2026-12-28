# Legacy Macros visual baseline

On 2026-12-02, the stock Windows launcher used a disposable 1516 × 937 profile at 100% scale with both Paste Sequences shortcuts disabled. Exact `macro` showed **macro: edit macros** and opened the compact attached **Macros** window. It showed label/description rows and exact Edit/Remove actions above the fixed Add Macro and Close footer. The observed stock surface supported an attached presentation and exposed no Pop Out control. [Saved list](egui/list.jpg)

Edit kept the Identity and Steps sections in the same window. Save and Cancel stayed visible when the stock compact form scrolled. Automatic delay projected the 1.0 s default; turning it off exposed a per-step delay alongside Arguments, Up, Down and Remove. Add a step offered fuzzy Category, Filter, Arguments and provider results. [Compact edit](egui/edit-compact.jpg) · [Automatic delay](egui/edit-automatic.jpg) · [Category](egui/category.jpg) · [Provider result](egui/step-result.jpg) · [Manual delay](egui/step-manual.jpg)

Adding the inert `mkmacro list` result and setting a manual 0.3 s delay saved one step on **Inert legacy fixture**. The unrelated **Legacy witness** row remained unchanged. The canonical file SHA-256 was `560371B5FEC1AC0DC8E318B6F267ED54527926808FBC1F1F9D3D6542E5C37FC5` and the fixture exited 0. No macro or step was executed. [Saved acknowledgement](egui/saved.jpg)

A separate clone of the saved fixture removed only `Inert legacy fixture` through its saved row. Stock removed it immediately with the general destructive-confirmation preference enabled. The file retained only `Legacy witness` at SHA-256 `A3CDC3E0C495348735EDE1D9DB83541ECE0BE4DF71B8670AA10D177F5D639026`. The process exited 0. [Remaining witness](egui/removed.jpg)

## GPUI compact attached authoring

The matched GPUI replay used the same 1516 × 937 profile and canonical file with both Paste Sequences shortcuts disabled. Exact `macro` opened the attached **Macros** window. The compact list placed Edit and Remove on each saved row and kept Add Macro and Close together in the fixed footer. The scrollable editor exposed Identity, Automatic delay, per-step Arguments and manual delay, and a passive Category picker. The picker offered the inert `mkmacro list` action. [List](gpui/list.jpg) · [Edit](gpui/edit-compact.jpg) · [Picker](gpui/step-result.jpg) · [Automatic delay](gpui/edit-automatic.jpg) · [Manual delay](gpui/step-manual.jpg)

The initial authoring replay added the inert step and saved the stock-identical canonical file. Artifact `A5D7FD59B156DDDA50552EF6B41807FCC61FCD8882B61D856D11E23B1445EC6E` repeated the compact editor round trip, toggled Automatic delay on and back off, and saved the same 0.3 s manual delay at SHA-256 `560371B5FEC1AC0DC8E318B6F267ED54527926808FBC1F1F9D3D6542E5C37FC5`. The pinned stock and GPUI fixtures both retained a modified label after title Close. The GPUI pin immediately raised the same draft, and Cancel preserved the saved bytes. Moving the attached frame moved it independently of Search and the Dashboard. [Save](gpui/saved.jpg) · [Stock pinned draft](egui/pinned-keeps-draft.jpg) · [GPUI pinned draft](gpui/pinned-keeps-draft.jpg) · [Moved frame](gpui/moved-attached.jpg)

A separate corrected GPUI fixture removed only the authored row and reached the stock witness SHA-256 `A3CDC3E0C495348735EDE1D9DB83541ECE0BE4DF71B8670AA10D177F5D639026`. The corrected fixtures exited 0. Authoring and picker actions did not execute any macro. [Removal](gpui/removed.jpg)

## Stock saved toolbar and named Search

In a separate stock disposable profile with **Macros** frontmost, clicking its saved toolbar button removed the pin and closed the panel immediately. The Settings file no longer listed `MacroDialog`, while the macro file retained SHA-256 `560371B5FEC1AC0DC8E318B6F267ED54527926808FBC1F1F9D3D6542E5C37FC5`. [Before](egui/pinned-toolbar-before.jpg) · [After](egui/pinned-toolbar-after.jpg)

With the panel closed, `macro list` showed **Inert legacy fixture** and **Legacy witness**, in saved order. `macro Legacy w` narrowed the results to the witness. Neither row was selected. [List](egui/named-list.jpg) · [Filtered list](egui/named-filter.jpg)

A separate stock fixture activated **Inert ordered fixture** from `macro list`. Its log recorded First inert step and Second inert step in order, about 31 ms apart with a stored 30 ms delay. Both steps were the typed informational `missing:status:complete` action with empty arguments. The process exited 0, and the macro file stayed at SHA-256 `C0B2D63E0AB2FE4446931A903E1B696896B832FEFFCD2B6EAA7DC6CAFAAE5E62`. [Before](egui/named-inert-before.jpg) · [After](egui/named-inert-after.jpg)

## GPUI checked saved toolbar

Artifact `1DB612AD8B4BE4FF42D2925B9F61FEF7FFE4A39301FCA3DBAE6C7F3DF4502FC7` loaded the stock-matched pin. With Mouse/Keyboard Macros in front, the Macros toolbar button raised its attached panel and retained the saved pin. Title Close kept a modified label in the pinned draft. Clicking its frontmost toolbar button removed the pin and closed only the Legacy panel after the Settings write. The separate Mouse/Keyboard Macros panel stayed open. [Before](gpui/pinned-toolbar-before.jpg) · [Raised](gpui/pinned-toolbar-raised.jpg) · [After](gpui/pinned-toolbar-after.jpg)

The Settings file lost `MacroDialog` and both macro files kept SHA-256 `560371B5FEC1AC0DC8E318B6F267ED54527926808FBC1F1F9D3D6542E5C37FC5`. Both frontends exited 0. Cold GPUI startup kept the pin absent, and the bare Search command opened the two saved rows without the unsaved label.

## GPUI checked named Search

Artifact `55A6EA554E712DB7304CE820D3B0C5E0F03A73494226EC89EFAACC61FBA698F8` showed the named list in stock saved order and narrowed the query to the witness. Selecting the exact inert row acknowledged two steps in order and reported **Macro completed · 2 steps**. The logs recorded about 44 ms between the acknowledgements with a stored 30 ms delay. The file matched the stock SHA-256 `C0B2D63E0AB2FE4446931A903E1B696896B832FEFFCD2B6EAA7DC6CAFAAE5E62`, and the process exited 0. [List](gpui/named-inert-before.jpg) · [Filtered](gpui/named-filter.jpg) · [Completed](gpui/named-inert-after.jpg)

A distinct profile placed an unsupported dialog step after a permitted informational step. GPUI refused the plan at step 2. The log had zero step acknowledgements, and no dialog opened. The file stayed at SHA-256 `8AF3C59E38DE45EF7D50838FADC1ABFF7FCE30F2FF6B376B84A912829CE6B5FC`, and the process exited 0. The current runner accepts only the inert informational action. Ordinary effectful steps remain open. [Refused plan](gpui/named-refusal.jpg)

## Stock named saved Folder step

A disposable stock profile selected a named macro with one inert status step, a stored 30 ms delay and the exact saved **Owned folder replay** row. The log recorded both steps in order and Explorer opened the unique empty fixture directory. Its window address matched the saved literal path. The fixture exited 0, and the macro and folder stores kept SHA-256 `4CCD117C1014C84539111216B42295CD3EB6C92957019CB0DF09EF41A602FECC` and `1BD09DA01C21881171C9B30FE18BFC3AFE3C038CA7BCF6220723A0D548E24711`. [Named result](egui/named-folder-before.jpg)

## GPUI checked final saved Folder

Artifact `4B5312859932FD99DB7200CA7BF7E0149CCC6E5A89FAA2E1F482E772B841427E` ran the same ordered fixture. It acknowledged the inert step then the checked saved Folder step. A new Explorer window opened at the exact saved address, and GPUI reported **Macro completed · 2 steps**. The original Explorer windows stayed open. The disposable process exited 0, and both canonical files matched the stock bytes. [Named result](gpui/named-folder-before.jpg) · [Completion](gpui/named-folder-completed.jpg)

## Final saved document

The stock capture shows the exact named Legacy Macro row before activation. The replay verified ordered history in the named log and the exact disposable document tab. [Stock before activation](egui/named-document-before.jpg) · [Replay](../../../VALIDATION_LOG.md#g19-p108-legacy-macro-final-saved-document)

- [GPUI before activation](gpui/named-document-before.jpg)
- [GPUI completed](gpui/named-document-completed.jpg)
- [GPUI missing-target refusal](gpui/named-document-refused.jpg)

## Final saved application stock baseline

The stock captures show the exact named Macro result and the sole owned child's argument and working-directory witness title. [Before activation](egui/named-application-before.jpg) · [Child witness](egui/named-application-child.jpg) · [Replay](../../../VALIDATION_LOG.md#g19-p108-legacy-macro-final-saved-application-stock-baseline)

- [GPUI before activation](gpui/named-application-before.jpg)
- [GPUI child witness](gpui/named-application-child.jpg)
- [GPUI completed](gpui/named-application-completed.jpg)
- [GPUI mismatched arguments refused](gpui/named-application-refused.jpg)

## Saved App directory stock baseline

The stock captures show selection from the App catalog and explicit Save. Explorer delivery was verified by the exact address in the owned tab. [Picker](egui/directory-picker.jpg) · [Save](egui/directory-save.jpg) · [Replay](../../../VALIDATION_LOG.md#g19-p108-legacy-macro-saved-app-directory-stock-baseline)

GPUI [draft](gpui/directory-draft.jpg), [picker](gpui/directory-picker.jpg), [Save](gpui/directory-save.jpg) and [unavailable target](gpui/directory-negative.jpg).

The [corrected GPUI result](gpui/directory-run.jpg) shows “Macro completed · 1 step.” All seven captures measure 1518 × 969.
