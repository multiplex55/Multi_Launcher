# File Lock Inspector

G10 owns `file-lock`. The built-in `file_lock` plugin matches `filelock` and offers Inspect File Users. The typed action can also carry one absolute path. File Search offers Inspect file users for accepted file results and supplies the exact path through its retained host and result revision. A supplied path prefills the owner and waits for Inspect. Downloads Triage currently routes files to Hash Generator and directories to Folder Size.

`src/gui/file_lock_dialog.rs` owns controls, bounds of action authority and the native picker. `src/file_lock/session.rs` owns generation-scoped worker/refresh/cancel state. `src/file_lock/windows.rs` probes file identity, asks Windows Restart Manager for registered users and rechecks the file before publishing. Process metadata uses limited query rights and exact PID plus creation time. This surface reports file users and does not change their processes or file locks.

| Criterion | Source-backed behavior |
| --- | --- |
| FILE-LOCK-01 | Open directly with no implicit inspection or accept the current File Search file prefill. Choose file opens the originating native picker. Inspect/Refresh require a valid current path and idle admission. |
| FILE-LOCK-02 | Display inspecting, refresh, cancel, empty-success and error outcomes for the exact current path. Cancel, a changed selection or stale generation cannot publish old rows. Present Restart Manager's result as reported use. |
| FILE-LOCK-03 | Expose bounded, selectable process rows with PID, application/service label, local start time and raw FILETIME, executable path or metadata-unavailable feedback. Keep keyboard selection and scroll. Copy snapshot uses only the current successful inspection. |
| FILE-LOCK-04 | Reveal executable is available only for the current eligible row. Revalidate the exact live process identity, creation time and local regular image path, then reveal the current path in Explorer. This action never launches the executable. |
| FILE-LOCK-05 | Retain the inspection and current selection across eligible Dock/Pop Out, with remembered presentation and exact native owner. Retained pass, host epoch, path and generation gates prevent stale picker, worker and reveal effects. Close retires current output and cancels work. |

## GPUI inspection pane

Enter `filelock`, choose a file, and select Inspect. The pane shows the shared inspection status and a bounded list of reported users. Selecting a different file returns the pane to idle. Cancel retires the displayed submission while the native call settles. Dock and Pop Out keep the inspected file, running work, selected user and scroll. The File Search selected-file action prefills the exact file and waits for Inspect. Copy snapshot uses the stock report format. Reveal executable revalidates the live selected process and selects its current executable in Explorer. Paired Windows replay remains open for these actions, selection and keyboard behavior in both hosts. [Focused pane and owned holder evidence](../CHECKPOINTS.md#g10-file-lock-inspector-pane) · [Host evidence](../CHECKPOINTS.md#g10-remembered-file-lock-dock-and-pop-out) · [File Search prefill evidence](../CHECKPOINTS.md#g10-exact-file-search-prefill-for-file-lock) · [Report action evidence](../CHECKPOINTS.md#g10-checked-file-lock-snapshot-and-executable-actions)

Use `file_lock_ui_file_search_prefill_requires_a_retained_result_menu_action`, `file_lock_ui_choose_file_is_retained_and_discarded_without_inspection`, `file_lock_host_preserves_held_inspection_selection_and_reveal`, `file_lock_ui_stale_ready_reveal_is_retired_and_failed_check_is_not_actionable` and `file_lock_session_refresh_runs_latest_only_and_rejects_stale_result` for the affected seam. The existing `native_reports_disposable_holder_then_release` is an isolated Windows Restart Manager service fixture. The matched Windows GUI receipt requires native picker selection or the File Search row action followed by Inspect.

## Owned Windows comparison

Both frontends inspected the exact disposable holder. GPUI preserved the selected holder across native rehosting, but the File Search source covered the attached Inspect control after prefill. Stock uses a compact floating frame. The next change must make the GPUI Inspector reachable without closing File Search and preserve native retention. [Evidence](../evidence/visual/file-lock/README.md)

The attached Inspector now floats above File Search and keeps its own geometry. Owned Windows replay verified prefill, explicit inspection, retained report and selection through native transitions, checked executable reveal and a fresh empty result after release. The long process button still truncates the executable path at default size. Stock presents those fields on separate lines. [Validation](../VALIDATION_LOG.md#g10-p202-file-lock-floating-workspace)

The structured report separates PID and application name from the wrapping start time, FILETIME and executable details. Windows replay verified a moved and narrowed frame, keyboard row selection and Refresh on the same report after release. Snapshot Copy has fake-backend coverage and awaits an isolated native clipboard. [Validation](../VALIDATION_LOG.md#g10-p202-file-lock-structured-report-and-keyboard)
