# Bind Mouse Gesture Action

G21 owns `mouse-gesture-bind-action`. `mg add` opens the binding editor from the root. Add Binding or Edit opens the same child for the exact retained gesture and binding. The directory route reveals the already published binding.

| Criterion | Source-backed behavior |
| --- | --- |
| GESTURE-BIND-01 | Preserve the private label, kind, action, query, arguments and enabled draft. Support Execute, Set Query, Set Query and Show, Set Query and Execute, and Toggle Launcher with the appropriate fields. Browsing and selecting an action update only the draft. |
| GESTURE-BIND-02 | Save checks required inputs, activation release, current retained host, parent session, child instance, stable row tokens and expected source. Reject stale replacement or deletion. Cancel leaves storage intact. Failed save restores the prior committed database. |

Select `every_dialog_variant_routes_through_the_typed_host`, `root_binding_on_empty_database_can_save_without_pending_rename`, `hosted_binding_uses_stable_tokens_and_rejects_replaced_source`, `native_mouse_binding_inherits_parent_and_keeps_its_session` and `jump_mode_mouse_gestures_binding_native_ids_follow_reorder`. `G21-EGUI-GESTURE-AUTHORING` verifies the actual child opens and Cancel returns to a gesture with no bindings. Save and GPUI remain pending.

The [Windows stock reference](../evidence/visual/mouse-gestures/egui/bind-query-and-show.jpg) shows the Bind action child beside its parent manager, with Label above the inline Type group, the selected type's fields next, and Save and Cancel together in the footer. The child has its own Pop Out control. Preserve that organization when reconciling the GPUI dialog, including the query picker and the child host's separate lifecycle.

## Checked GPUI bindings

The retained gesture editor can save an exact Set Query binding while retaining other bindings and their enabled or unsupported state. The retained editor also supports creating or editing the ordinary local application Execute binding, with its path and Args. The exact released binding uses the shared launch worker. The separate child host, other binding kinds and native release and focus replay remain open. [Gesture Execute checkpoint](../CHECKPOINTS.md#p018-checked-local-application-gesture-execute) [Mouse Gestures checkpoint](../CHECKPOINTS.md#p018-checked-ordinary-mouse-gestures)

Existing enabled Set Query and Show bindings with a nonempty single-line query can now use the checked GPUI reveal route. The action retains its stock persisted kind and passes its exact query to Search. Focused Nextest run `264f4aa8-d80e-4724-9159-f12fde61ff57` passed the exact Show outcome and the existing release-authority regression.

The retained GPUI editor can also edit an existing Set Query and Show binding in place. Saving its label and query preserves its kind and enabled state. Focused Nextest run `1f2811b8-84a3-4e35-90ab-90d9c4e4359c` passed the persistence and exact Show outcome tests. The locked Windows launcher built in 4m 43s (SHA-256 609F6CDACA8578A32ED277E51C09A21B504381AE7A1BD94CB743CE1C3E1FFF0F). From mg edit, the attached manager edited the existing disabled Show binding and saved its exact new label and query, including leading and trailing spaces. The binding kind and disabled state persisted, and the sibling Set Query entry matched the initial fixture. Native stroke release remains open.

The existing GPUI Bind action dialog now offers Show launcher for new query bindings. With it selected, Save appends the stock Set Query and Show kind. Leaving it off creates plain Set Query. Existing edits retain the stored kind. The locked launcher check passed in 3m 09s and Nextest run b2a891f9-dadc-477d-bd3f-136c6dd5a929 passed both focused creation and editing cases. The Windows replay verified byte-exact Cancel and Save appended only the requested Show binding with exact query whitespace. The original bindings and disabled parent gesture were preserved. [GPUI and stock captures](../evidence/visual/mouse-gestures/README.md)

Saved Toggle Launcher bindings now use the same checked launcher visibility owner as gesture Query Set. The visibility owner decides the opposite edge at admission and rechecks the exact release, source HWND, launcher HWND and revision before moving the native window. Reveal uses the checked placement and activation path without editing Search. Hide rechecks release authority, the restart fence and competing requests before restoring foreground. The original focused Nextest run 3cb8dda5-bda7-4f9e-ac46-9b43ad6448c4 passed 5 cases. After independent review and the focus-return guard correction, the launcher gesture rerun df34d0e9-085d-4472-9e65-bcc8f1231171 passed 6 cases. Native stroke replay and Toggle authoring remain open.
