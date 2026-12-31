# Downloads Triage

G11 owns `downloads-triage`. The built-in `downloads_triage` plugin accepts `downloads`, `downloads triage` and `downloads triage center` and emits the payload-free typed open action. `src/gui/downloads_triage_dialog.rs` owns the retained form and selection. `src/gui/downloads_triage_runtime.rs`, `src/downloads_triage` and the existing file transfer service own scan, exact admission, review data and file operations.

| Criterion | Source-backed behavior |
| --- | --- |
| DOWNLOADS-01 | Open one bounded Windows scan for the explicit profile root or Windows Downloads. Expose Choose root, Use Windows Downloads, Refresh and Set destination suggestion through their checked owner. Preserve root and suggestion in the versioned Downloads store. An unavailable explicit root reports its failure. |
| DOWNLOADS-02 | Present scan limits, failures, cancellation and separate skipped reasons. Search names by case-insensitive substring. Keep All/Unreviewed/Reviewed/incomplete/large/old installer/archive/same-size filters, grouping by type/age/size/origin, and name/modified/largest sort. Use bounded pages. Filter and sort do not broaden an exact checkbox selection. |
| DOWNLOADS-03 | Show accepted file times and sizes, reviewed state, class, same-size suspicion versus verified equality, and full or selected extraction provenance. Save reviewed actions against exact durable metadata. Compare accepts two eligible equal-size files and records verified byte equality locally. |
| DOWNLOADS-04 | Open, Reveal, Rename, Inspect and Extract require one exact current entry. Validate single-leaf Rename without overwrite. Copy/Move hands exact selected sources to File Operations Center for review and queueing. Inspect hands files to Hash and directories to Folder Size. Extract hands one eligible ZIP and suggestion to the ZIP utility. |
| DOWNLOADS-05 | Confirm Recycle Bin in the same viewport with bounded pages of exact armed paths. Confirm and Cancel have their own retained authority. Selection, scan or owner changes invalidate the decision. Dispatch through the existing Windows recycler and report confirmed/attempted/stopped/issues. |
| DOWNLOADS-06 | Preserve live dock/popout presentation and accepted-origin child delivery. Root-hidden operation remains observable. Close retires accepted selection, confirmation and active work. Replaced scans and windows reject late results. |

`G10-EGUI-ZIP-HANDOFF-PREVIEW` records the actual `downloads` route, isolated scan, exact item checkbox selection and ZIP handoff. Filters, files, Recycle Bin and most host criteria remain pending. Use `downloads_triage_dialog_session_retires_selection`, `downloads_triage_runtime_marks_exact_rows_and_rejects_a_stale_transfer_ticket`, `downloads_triage_review_is_durable_and_bound_to_the_exact_revision` and the affected scan/rename/compare tests. The actual native Recycle Bin fixture is ignored by default and belongs only in disposable acceptance. The first GPUI Inspect packet is verified.

## First GPUI Inspect checkpoint

Start with the canonical read-only Downloads scan and the regular-file Inspect dependency for G04. Load the versioned Downloads preferences from the current app profile. Use the explicit root when present, including its failure path, and the existing Windows Downloads resolver when unset. Preserve scan limits, completion, skipped reasons and each accepted entry's original snapshot. Keep preference reads and scanning in the worker.

Mount a retained docked Triage pane from the stock Downloads aliases with the current plugin and Search capability gates. Show the resolved root, bounded pages, status, Refresh and one exact selected entry. Refresh and close retire older selection authority and cancel the active scan. Check the mounted view and scan generation before accepting any receipt.

Inspect a current regular file by rechecking its original metadata off the UI thread. Apply the result only to the same live scan, selected entry and focused origin. Deliver the exact path through the shared Hash File opener, retaining current Hash work for the same file and clearing old results on a different file. The user calculates explicitly. Directory Inspect, background transfers, persistent review and the other G11 criteria stay in their existing packets.

Use scoped locked fast-dev checks, one focused Nextest batch and an owned Windows replay. The disposable corpus has two files with known different digests, a directory, and an independently replaceable stale file. The 15 focused tests and Windows replay verified first and repeated file Inspect, changed-file clearing, directory refusal, stale metadata refusal, keyboard return and the unchanged canonical Downloads store. Checked restart opened egui on the same profile and showed the same four directory entries. Directory Inspect to Folder Size and the other DOWNLOADS criteria remain open. [Exact receipts](../VALIDATION_LOG.md#g11-and-g04-checked-downloads-triage-inspect-to-hash)

### ZIP archive handoff from Downloads Triage

GPUI offers Extract ZIP for one observed regular ZIP and uses the retained extractor's exact-open request. Windows verified the attached catalog, handoff to the same existing popup, and a retained Dock return. Preview required an explicit action and the proposed sibling remained absent. [Replay](../VALIDATION_LOG.md#g10-and-g11-checked-downloads-triage-to-zip)

Checkpoint evidence and remaining native gates are recorded in [Search/Replace hosting and Downloads Triage](../VALIDATION_LOG.md#searchreplace-hosting-and-downloads-triage).

GPUI supports canonical review marks and guarded single-entry rename through the shared no-replace operation. Cancellation and mutation-state checks revoke stale Inspect and ZIP authority. Hosted cancellation and stale confirmation tests passed. Successful native rename and Recycle remain pending. [Verification](../VALIDATION_LOG.md#guarded-replacement-and-downloads-mutations)

Checked Recycle now shares selection with review marks and limits confirmation to 128 entries in pages of 50. The shared native adapter validates ownership and reports partial outcomes. Tests covered bounds, stale selection and invalid ownership. Native recycling remains pending. [Verification](../VALIDATION_LOG.md#downloads-recycle-and-hot-folder-enablement)

Checked Open, Reveal and Compare use exact review receipts and guarded background settlement. Copy and Move transfer review remain pending. [Verification](../VALIDATION_LOG.md#qr-clipboard-and-downloads-triage)

Copy and Move prepare checked review in the docked File Operations Center. [Verification](../VALIDATION_LOG.md#downloads-handoff-and-calculation-comparison)

Refresh retained the Alpha filter. Closing and reopening cleared Search names and showed both synthetic files. [B01 replay](../VALIDATION_LOG.md#b01-sensitivity-results-and-ordinary-controls)
