# Folder Repair

GUI IDs `universal-action-sheet`, `launcher-result-context-menu` and `add-action` cover the entry routes and retained form. Captured on November 30, 2026 at 100% Windows display scaling with a 1516 × 937 physical-pixel launcher, dark theme and both Paste Sequence shortcuts disabled. The disposable catalog contained one saved alias pointing to a missing directory and a separate existing replacement directory.

The stock capture and initial GPUI comparison use the locked executable SHA-256 `35BB880A31A89611C55C065B3D4C1755327D7E8B28AF18652E455EE58E7772E0` with source represented by `41d892b20`. The corrected GPUI capture uses the source in this implementation checkpoint and locked `fast-dev` executable SHA-256 `AE6AD6142F76CC985BD0990E75769E6E6C3FE48552F18837A634FA53559F23A7`.

Search `f Folder Repair Replay 173`, select the row and press Ctrl+Enter. Repair target opens an attached floating form with the saved label, alias and original path above the blank replacement input. Choose folder sits below the input, with Confirm repair and Cancel together in the footer. Stock measured approximately 340 × 420 physical pixels and GPUI measured 380 × 420. GPUI wraps the long path at the wider body width, uses the standard workspace header and gives Choose folder the available row width. Both keep the same field and action order and keep the form separate from Search.

- [Stock missing-folder repair form](egui/missing-folder.jpg)
- [GPUI missing-folder repair form](gpui/missing-folder.jpg)

The first GPUI replay showed Set Alias and Remove Folder. The first candidate that exposed Repair reproduced a main-thread stack overflow opening the form. Separating the ordinary App form and the repair body, path controls and footer into distinct render functions corrected it on the same route.

The corrected GPUI replay opened Repair through Ctrl+Enter and the exact row's right-click menu. Cancelling the owned native picker retained the form and blank path. Cancelling the form returned to Search and preserved the original store bytes. Confirming a typed replacement updated the single record's path, preserved the label and alias, and refreshed and refocused Search. The replacement directory did not open. Stock egui had already committed the same fixture change on its own replay.

A separate GPUI replay selected the replacement in the native folder picker. Selection populated the retained field without changing the store. An external alias edit made the open draft stale. Confirm refused the stale request, retained the replacement field and preserved the external edit byte for byte.

The `o Folder Repair Replay 173` replay selected the exact Folder row alongside the Calendar command, repaired it via Ctrl+Enter and returned the new path under the unchanged Omni query.

The same candidate from `805495b4d` ran both frontends against separate copies of a cross-store fixture. Each changed the exact Folder path, Favorite target, History pin ID, Usage key and Mouse Gesture Execute binding. Count, alias, labels, query, timestamp and other metadata stayed intact. The sibling folder and Usage key, Favorite and pin with arguments, and gesture bindings with arguments or Set Query all stayed intact. All five canonical results matched and no repair journal remained. Radial and authorization-bound Hot Folder conflict cases are outside this replay.

The App Repair layout change in b4e66aa9c was replayed through Folder Repair on November 30, 2026. The same dark 1516 × 937 launcher and disposable folder were used with both Paste Sequence shortcuts disabled. Locked executable SHA-256 DB696CE4C3808336230EEB82A20780B82700E06A155A3AEDB932B8B136CEC175. The 380 × 420 default frame showed its input, picker and footer together. At the 320 × 300 minimum, scrolling exposed the replacement path and Choose folder while Confirm repair and Cancel remained visible. Confirming the existing disposable replacement at minimum size preserved the folder alias and returned focus to the original Search query.

- [Minimum Folder Repair with replacement controls visible](gpui/minimum-folder-repair.jpg)

## Protected reference refusals

November 30, 2026, Windows GPUI on the locked b4e66aa9c candidate, SHA-256 DB696CE4C3808336230EEB82A20780B82700E06A155A3AEDB932B8B136CEC175. Separate disposable profiles used the same missing Folder row and an existing replacement. Both Paste Sequence shortcuts were disabled. One profile stored an exact Folder reference in the Radial center action. The other stored a disabled authorization-bound Hot Folder rule targeting the exact Folder.

The ordinary Folder Repair form refused both requests with the specific owner diagnostic and retained the attempted replacement in the draft. Cancel closed the form. The Folder store and each owner file stayed byte-identical, and neither fixture acquired a repair journal.

Stock egui on the same locked candidate then replayed both protected fixtures. It showed the matching Radial and Hot Folder refusal in the repair form and retained the replacement. The saved Folder and owner bytes remained identical after both frontends. No repair journal appeared.
