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

The GPUI manager matches the stock default size, compact upper toolbar region, left catalog, and right property and step columns. Its default location is lower, it keeps Name visible, and it exposes a smaller set of actions. Add Action and Action Editor still occupy the same region inside the manager. Stock allows the independent Catalog and Action Editor frames to stay visible concurrently and rehost on their own. Those separate hosts, the compact property disclosure, Action Editor annotations and step settings, and shared-engine Run remain open.

## Stock mixed child hosts

On 2026-12-02, the stock frontend in artifact `4400AFD0EC912433EAE6CF34BF21A913DBAD5413916EBB4BF2259B47333A8041` used the same 1516 × 937 launcher and the saved two-macro fixture. An attached manager selected the 750 ms Delay macro. The Add Action filter `Delay` and Timing result survived the catalog's Pop Out into HWND 29101468, declared at 522 × 612 including window chrome. Choosing Delay there opened its own native Action Editor, HWND 23006694, at 642 × 752. The catalog remained open and inactive while the editor was active. [Attached filtered Catalog](egui/catalog-filtered-attached.jpg) · [Native Catalog](egui/catalog-native-filtered.jpg) · [Native Fixed editor](egui/delay-native-fixed.jpg)

Random Range values 25 and 50 and the fixed Apply and Cancel footer survived Action Editor Dock. Only the Editor HWND retired. Its independent launcher frame returned while the catalog remained native, and Cancel kept the same Catalog HWND and filter. Bringing that catalog forward and docking it restored the attached Catalog with the same filter. [Native Random Range](egui/delay-native-random.jpg) · [Action Editor returned to the launcher](egui/delay-docked-from-native-catalog.jpg)

After closing the Catalog, the manager popped out to HWND 57805822. Its Add Action command opened a standalone native Catalog at HWND 49744228 and kept the previous catalog filter within the same manager session. Dock attached only the child to the launcher, leaving the manager native. Stock disables manager rehosting while a child is open. The fixture exited 0 and the saved document SHA-256 stayed `9E9A7F53E7E2D6659E58422AF2B09596BB65405BB64EDCA4D23B52F1D879C2FC`. No macro ran and no recording started. [Catalog docked with native manager](egui/catalog-docked-with-native-manager.jpg)
