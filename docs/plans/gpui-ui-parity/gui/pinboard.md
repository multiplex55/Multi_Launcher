# Screenshot Pins

G22 owns `pinboard`, the root-layer list opened by `pinboard list` or Apps → Pin List. The typed route shows and focuses the launcher if needed. The presenter shares live pin state with independent native pin windows.

| Criterion | Source-backed behavior |
| --- | --- |
| PIN-LIST-01 | Preserve empty and populated states, stable row identity, live status, Pause/Resume, topmost, click-through, opacity and reset. Focus Recover All when recovery is available, otherwise Close All when pins exist. The empty list has no action focus. |
| PIN-LIST-02 | Recover, Close, Recover All and Close All act only on current live IDs and owners. Preserve existing eight-pin and byte budgets and the separation between listing, static capture and live source selection. |

Select `pinboard_typed_actions_reach_the_gui_host_without_generic_visibility_or_focus_policy`, `pin_list_is_keyboard_focusable_and_stale_rows_cannot_reopen_closed_pins` and `pin_opacity_ui_toolbar_and_pin_list_share_validated_state`. Paired Windows verified the attached empty list, disabled bulk controls, dismissal and preserved Search. GPUI resize also passed. Live rows, capture, collapse and full presentation remain open. [Paired evidence](../evidence/visual/pinboard/README.md)

G22 static controls now check exact native mount and desired/acknowledged state and recovery. Live pin evidence remains pending. [Verification](../VALIDATION_LOG.md#pinboard-controls-and-mouse-settings)

Live pin implementation shares reservation and backend authority with the pin list. Frame leases, wake and selection exclusion protect the first-frame staging, restore and drain sequence. Pause/Resume and exports use current ownership. Native live capture, input, visual and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#live-pinboard-and-coordinate-commands)

## Live Screenshot Pins list checkpoint

Live rows show stock status and a single Pause or Resume control. Exact list and pin mounts, rendered status, foreground, visibility revision and admission protect the shared board operation. Terminal status and unavailable native controls disable the toggle. The existing child wake notifies the current open list only. Focused verification passed with fake live transitions and stale mount and status coverage. Actual desktop and formal acceptance remain pending. [Verification](../VALIDATION_LOG.md#visual-alignment-and-distribution-and-live-screenshot-pins-list)
