# MultiManager

G24 owns `multi-manager`. Bare `mm` opens the retained MultiManager workspace in an independent attached frame beneath Search. [MultiManager attachment checkpoint](../CHECKPOINTS.md#p010-attached-floating-multimanager) Workspace and binding stores own saved data. The app worker owns native capture, reconnect and window operations.

| Criterion | Source-backed behavior |
| --- | --- |
| MULTIMANAGER-01 | Preserve stable workspace cards, reorder, expand, enabled state, workspace hotkeys and save/reload. Keep exact inline Reload, Delete Workspace and Delete Window decisions. Check the current row before applying window deletion. |
| MULTIMANAGER-02 | Preserve current pending capture overlay/status, one-shot and bounded multiple capture, native Enter/Escape/skip, and launcher exclusion. Bind results to the accepted action and workspace. Cancel clears exact pending work. |
| MULTIMANAGER-03 | Preserve local home/target geometry, labels and desktops, explicit destination and movement, snapshot/reconnect processing and single-flight checked completion. Discard stale patches on a later owner edit. |

Select `activating_mm_open_opens_multi_manager_dialog`, `cancel_hotkey_edit_leaves_stored_workspace_hotkey_unchanged`, `confirm_event_in_one_shot_mode_clears_pending_capture`, `cancel_event_clears_queue_and_pending_session`, `recapture_during_reconnect_discards_stale_patch` and `only_one_reconnect_job_can_run`. Use isolated empty workspaces with capture and reconnection disabled for authoring observation. `G24-EGUI-MULTI-MANAGER-ROUTES` verifies the actual inactive workspace utility opens independently. GPUI docked workspace authoring, saved binding summaries, checked `mm restore bindings`, per-row Reconnect, whole-catalog `mm reconnect`, automatic Reconnect on launcher load, Save HWND Snapshot, current-desktop Home/Target, Send All Home and one-shot Capture Active Window have focused evidence. [Send All Home checkpoint](../CHECKPOINTS.md#p010-checked-multimanager-send-all-home) [Binding snapshot checkpoint](../CHECKPOINTS.md#p010-checked-multimanager-save-hwnd-snapshot) [Startup Reconnect checkpoint](../CHECKPOINTS.md#p010-automatic-multimanager-reconnect-on-launcher-load) [Restore Bindings checkpoint](../CHECKPOINTS.md#p010-checked-multimanager-restore-bindings) Expanded Details now offers checked member Alias, Home and Target edits and Swap. Apply updates the workspace draft. Toolbar Save uses the existing checked store. The matched Windows replay covered owned-window capture, reconnect, snapshot Save and Restore, exact current-desktop Send All Home, multi-capture and recapture. Runtime activation, cross-desktop placement, and remaining controls are open. [Window layout checkpoint](../CHECKPOINTS.md#p010-checked-multimanager-window-layout-authoring) [Whole-catalog Reconnect checkpoint](../CHECKPOINTS.md#p010-checked-whole-catalog-multimanager-reconnect) · [Capture checkpoint](../CHECKPOINTS.md#p010-one-shot-multimanager-capture-active-window) · [Placement checkpoint](../CHECKPOINTS.md#p010-checked-multimanager-reconnect-and-placement)

[MultiManager visual comparison](../evidence/visual/multi-manager/README.md).

Windows replay verified the desktop distinction in explicit placement. Send All Home used the current desktop, and Move to Target skipped a workspace bound to a different desktop. [Target desktop replay](../evidence/visual/multi-manager/README.md#target-bound-to-another-desktop)

## Workspace hotkey runtime

GPUI starts one launcher-lifetime hotkey poller from the configured workspace path. It loads the canonical catalog, reuses shared chord admission and Toggle behavior, and checks exact source bytes and native identities before movement. The capture reservation prevents concurrent activation and capture. Unsaved drafts have no effect. Saving a reset, disabling the provider, or changing the workspace source retires the corresponding runtime authority.

Windows replay verified saved chord Home and Target movement, disabled runtime, capture suppression, and the transition from unsaved reset to saved removal. Live rotation exchanged two owned windows between saved slots. The toolbar shows the last workspace handled by the runtime. A live chord also verified transfer and Target geometry on a bound desktop. [Native hotkey replay](../evidence/visual/multi-manager/README.md#live-workspace-hotkey) [Cross-desktop replay](../evidence/visual/multi-manager/README.md#cross-desktop-hotkey-activation)

## Settings and persistence

The independent attached Settings form supports checked source paths, startup Reconnect, capture exclusion, Enabled, the hotkey poll interval, Auto-save, and Save on launcher exit. Its collapsible title bar retains unsaved fields. Live Windows replay verified the Auto-save settings round trip, conflict-safe workspace and Reconnect binding writes, and persistence on both ordinary exit and confirmed restart into egui. Other settings remain open. [Settings and persistence replay](../evidence/visual/multi-manager/README.md#attached-settings-collapse)

Virtual Desktop bindings use retained draft ownership and checked persistence. [Verification](../VALIDATION_LOG.md#regex-oversized-drafts-and-workspace-bindings)

## Workspace authoring baseline

Paired Windows replay verified Add, Rename, Rotate, Move up, Delete Cancel, Save and Reload against disposable workspace files. Saved contents matched after normalizing the generated ID. Corrected GPUI retained disclosure on reorder and delete, preserved the draft and showed an error after failed Reload, and reported success after restoring the saved file. Full Reload still collapses GPUI rows while stock retains disclosure. [Evidence](../VALIDATION_LOG.md#g24-p010-multimanager-workspace-authoring-baseline)
