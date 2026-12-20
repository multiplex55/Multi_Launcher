# Hot Folder Manager

G21 owns `hot-folder-manager`. The typed `hotfolder:open` action opens or restores the root-layer manager. The rule store and application driver own effects, watcher state and runtime history.

| Criterion | Source-backed behavior |
| --- | --- |
| HOT-FOLDER-01 | Show rules, quarantine count, runtime status and terminal history. Preserve separate Pause and Resume, plugin disable and manager-close semantics. The manager opens an empty store without admitting watches. |
| HOT-FOLDER-02 | Preserve New/Edit drafts, watched and destination directories, filters, typed actions, settling controls and native chooser owner/request/draft checks. Test Rule only reads sample metadata. Save persists a disabled rule. |
| HOT-FOLDER-03 | Preserve deletion, undo, confirmed history clear and enablement authorization for the exact current revision, fingerprint and capability. The strong confirmation requires explicit acceptance. Stale choices and drafts cannot publish. |

Select `hotfolder_provider_and_payload_free_controls_use_the_typed_bus`, `hotfolder_editor_popup_and_path_ticket_are_bound`, `m10e_test_rule_reads_sample_metadata_without_live_runtime_effects`, `condition_edit_retires_a_previously_prepared_enable_confirmation` and `hotfolder_confirmation_jump_focus_does_not_accept`. `G21-EGUI-HOT-FOLDER-AUTHORING` verifies native empty manager, draft, picker cancellation and zero admitted roots. Paired Windows also verifies the attached GPUI disabled Rename draft, owned picker cancellation, explicit Save and stock cold readback. Runtime, advanced controls and full presentation remain open. [Paired evidence](../evidence/visual/hot-folder-manager/README.md)

Checked Enable/Disable now uses the app-owned shared driver. Reload reconciles disk state and pauses on invalid data. Request acknowledgement and draft retention are guarded. Native Rename/Copy/Move capability is available. External automation and pause/resume command routing remain pending. [Verification](../VALIDATION_LOG.md#downloads-recycle-and-hot-folder-enablement)
GPUI routes cached stock Open/Pause/Resume commands through the retained driver with checked membership, acknowledgement and restart ownership. Feedback is scoped to its query and command epoch. Native and visual acceptance remain pending. See [verification](../VALIDATION_LOG.md#folder-diff-operations-and-hot-folder-commands).

The edit path clones the full original rule, retaining non-Rename actions, conditions, trigger and filter fields. Edits and undo explicitly disable the rule. Delete checks the captured snapshot, ID and revision and fails closed on stale or unknown state. Cancel and Escape retain the manager. Undo is offered only for acknowledged deletion. Advanced action authoring and external dispatch remain open. [Verification](../VALIDATION_LOG.md#hot-folder-editing-and-explorer-tabs-saved-list-operations).
