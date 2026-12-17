# MkMacro Recording Review

G19 owns `mkmacro-recording-review`. Stop Recording finalizes one owned result through the recorder runtime and queues it for [MkMacro](mkmacro.md). Open Recording Review can recover the retained review. The child owns editable proposal and exact review epoch. The macro draft owner accepts the reviewed insertion.

| Criterion | Source-backed behavior |
| --- | --- |
| MK-RECORD-REVIEW-01 | Preserve current immutable Literal/Cleaned and Generated/Editable proposals, diagnostics, confidence, annotations and provenance. Queue later completed recordings independently. Local range/edit/trim/delete/undo/redo and current Action Editor do not publish the draft. |
| MK-RECORD-REVIEW-02 | Apply binds exact captured macro and anchor generation. Missing/reused anchor requires explicit Append to end, and a missing target requires deliberate retarget. Apply inserts one typed undoable fragment. It does not save the store. |
| MK-RECORD-REVIEW-03 | Scope explicit playback preparation to current review selection, reject competing operations and preserve exact owner/epoch. Cancel retires current proposal, clears transient observations and advances the queue. |

Paired Windows replay verified automatic Review, queue handoff, exact anchor recovery, explicit Apply and Save, and trial playback for Delay. The checked GPUI path also prepares the effective range before consuming a one-use origin for editing key taps and Text Type. Focused tests cover stable proposals, refusal of unsupported action ranges, target drift, and exact ticket retirement. Positive Windows input delivery, other action families and presentation reconciliation remain open. [Trial playback](../VALIDATION_LOG.md#mkmacro-recording-review-trial-playback) · [Checked playback](../VALIDATION_LOG.md#mkmacro-checked-recorded-playback-library-evidence)

Paired selected-row replay verified blue selection and an initially collapsed Selected action details disclosure. GPUI retained the open disclosure and selection through Dock and Pop Out. Exact geometry, expanded source range and the detached Review Action Editor remain open. [Selected Review replay](../VALIDATION_LOG.md#g19-paired-launcher-command-and-review-presentation)

GPUI can now open a separate native Action Editor for a single proposal row with supported Delay, plain key or Text Type fields. The editor applies only to Review history. Paired Windows Delay editing and local Undo/Redo produced identical bytes only after separate Review Apply and Manager Save. GPUI also verified parent Close, child Cancel/Escape/title Close, attached Review and exact Preview Stop. Editor Dock, broader form coverage and remaining geometry stay open. [Detached editor replay](../VALIDATION_LOG.md#g19-paired-detached-review-action-editor)
