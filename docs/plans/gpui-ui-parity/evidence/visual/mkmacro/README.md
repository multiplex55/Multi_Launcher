# MkMacro visual evidence

The stock reference used the locked Windows artifact `9D1481E57532E75D7BD0F69F8706A80344DFFF0502AADD838A3CA2E2FE247BC0`, dark 1516 × 937 launcher at 100% scale, and a disposable canonical store. Both Paste Sequences global shortcuts were unset. The starting store contained inert macro ID 41, step ID 51 and one fixed 750 ms Delay. Its SHA-256 was `7A05AB8EE917A77FAC8C1AF1424BEBDD00BE38CECA2C641343480D2A9DFE3738`.

| Scenario | Stock egui |
| --- | --- |
| Exact `mkmacro` entry and default 920 × 620 attached manager | [Manager](egui/manager-attached.jpg) |
| Saved macro selection with compact step table | [Selected macro](egui/manager-selected.jpg) |
| Add Action beside the manager, with Delay under Timing | [Action Catalog](egui/catalog-attached.jpg) |
| Delay Mode, Duration and lower Apply and Cancel | [Fixed](egui/delay-fixed.jpg) |
| Delay Mode, Minimum and Maximum | [Random range](egui/delay-random.jpg) |
| Unsaved Name in the properties panel | [Attached draft](egui/manager-dirty-properties.jpg) |
| Same Name and selection after native Pop Out | [Native draft](egui/manager-native-draft.jpg) |
| Fixed Delay in the saved draft after Dock | [Saved Delay](egui/manager-saved-delay.jpg) |
| Save, Discard and Cancel for the retained dirty document | [Dirty close](egui/manager-dirty-close.jpg) |

The Action Editor Cancel returned to the retained catalog without changing the selected macro. A new Name survived native Pop Out and Dock. Apply added the default 1000 ms Delay in the draft. Save wrote macro ID 52 with that Name and step alongside the original fixture. A later dirty close and Cancel retained the edit. Discard and exact Search reopen restored the saved Name. The final store SHA-256 was `9E9A7F53E7E2D6659E58422AF2B09596BB65405BB64EDCA4D23B52F1D879C2FC`, and the fixture exited 0. No macro ran and no recording started.
