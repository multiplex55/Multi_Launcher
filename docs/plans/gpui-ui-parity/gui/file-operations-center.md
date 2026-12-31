# File Operations Center

The [queue checkpoint](../VALIDATION_LOG.md#file-operations-queue-and-mkmacro-direct-open-authoring) adds root-owned durable TransferJobs and receipts, exact review generation/ticket/choice checks and blocked-row Skip. Group decisions require compatible current selection. Queue explicitly approves and enqueues; separate Start arms the current queue only. Exact job controls cover pause, resume, cancel and reorder across retained queue, active and history views. Restart and shutdown retain ownership.

Focused tests cover frontend approval/enqueue, persistence failures, mixed blocked/stale choices, no write before Start, output and receipt identity, and stable accessibility job IDs. Native queue smoke remains blocked by the running stable executable. Recovery, Retry and Undo remain pending, with acceptance outstanding.

The [G11 draft checkpoint](../VALIDATION_LOG.md#g11-file-operations-draft-authoring-checkpoint) adds checked Copy, Move and Duplicate authoring, ordered source selection, destination and verification controls. Focused tests passed 42/42 in the authorized environment and independent re-review cleared the batch. Native draft authoring, queue and recovery acceptance remain pending.

The [post-correction paired replay](../VALIDATION_LOG.md#file-operations-paired-rehost-replay-2026-12-19) verified GPUI direct Pop Out/Dock draft and review retention and picker cancellation. Stock native retention and Dock, GPUI hidden-root/tray rollback, and broader workflows remain pending.

The direct GPUI host now exposes checked manual Pop Out and Dock with retained draft, review and source. Destination checks, source authority and rollback have focused evidence and architectural re-review. Native post-correction replay and broader Copy/Move, Queue and History remain pending. [Validation receipt](../VALIDATION_LOG.md#file-operations-direct-rehost-implementation)

The [paired direct preflight](../VALIDATION_LOG.md#paired-file-operations-direct-preflight-2026-12-19) reached read-only Duplicate review in both frontends with no transfer. Stock exposed Pop Out, while GPUI lacked the visible route. Native draft retention, host lifecycle, Copy/Move, Queue and History remain pending.

G11 owns `file-operations-center`. The built-in `file_operations` plugin matches `fileops`, `file operations` and `file operations center`. The accepted File Search toolbar or context action prefills the exact current source. Downloads Triage passes an exact Copy/Move source set and optional destination suggestion. Activity and Notification Inbox can focus an eligible exact job. Recovery decisions are part of the center's receipt History.

`src/gui/file_operations_center_dialog.rs` owns the retained draft, review and accepted host. `src/gui/file_operations_center_runtime.rs` reobserves exact source identity for review. The existing file transfer planner, `TransferJobs` and receipt services own queued and active work, interruption and durable receipts.

| Criterion | Source-backed behavior |
| --- | --- |
| FILE-OPS-01 | Open direct, source-prefilled, reviewed-source or exact-job routes. Preserve the accepted inputs and origin. Use the checked owning HWND for Choose files, Choose folder and Choose destination. Keep Copy, Move and Duplicate plus verification options, source/destination and readiness feedback. |
| FILE-OPS-02 | Review on its worker and reject source drift. Keep the exact draft revision, accepted review and target class. Display bounded plan rows and existing Reset, Skip, compatible Replace/Merge and validated Keep both decisions. Bulk choices apply to the exact compatible selection. |
| FILE-OPS-03 | Review is read-only. Queue reviewed transfer requires a current eligible plan. Start and reorder/pause/resume/cancel act on exact queued or active job identities. Preserve live phase/bytes/elapsed, verification state and terminal outcomes. |
| FILE-OPS-04 | History and receipt detail preserve exact job/item, evidence and pagination. Retry and Undo reopen a receipt-bound review with eligibility, one-shot queue and Cancel. Discard interrupted preview is explicit. A changed history owner or a consumed decision cannot retarget recovery. |
| FILE-OPS-05 | Preserve one retained dock/popout host, its draft and accepted presentation. Current session, host and retained pass govern actions and picker completion. Close retires pre-admission work and recovery review. The application-owned queue and active work remain observable. |

`G11-EGUI-FILE-OPS-DUPLICATE-REVIEW` records native File Search toolbar delivery of the exact result and a reviewed Duplicate target with Start disabled. `G11-EGUI-OWNED-DUPLICATE-RECEIPT` records separate Queue and Start, exact source and output byte identity, the completed receipt, and refresh and reopen in a new process. [Validation log](../VALIDATION_LOG.md)

Use `file_operations_center_file_search_handoff_is_exact_and_stale_safe`, `file_operations_center_picker_requires_current_owner`, `file_operations_center_stale_picker_and_close_preserve_draft`, and `file_operations_center_async_review_queue_and_start_are_separate` for the affected seam. Use disposable fixtures for conflict, interruption and recovery checks. GPUI and remaining native work are pending.

### Receipt recovery implementation

History summaries and details use pages of 50 and retain exact receipt, node and eligibility. Retry and Undo require a checked read-only preview and explicit Queue or Cancel. Queue obtains fresh approval and enqueues without starting. Start remains separate. The global response drain survives close and rehost and retains the exact enqueuing ticket through terminal response. Only preparation is cancellable. Receipt IDs are stable and unique.

Disposable job and receipt tests cover recovery and admission, including stale or wrong identities, duplicate decisions, mutation, cancellation and no writes before Start. [Validation receipts](../VALIDATION_LOG.md#file-operations-recovery-and-mkmacro-clipboardprompt-drafts). Native receipt recovery remains pending. Interrupted preview and explicit Discard remain separate work.

### Interrupted preview and explicit Discard

Interrupted history loads lazily through the persisted queue. Preview and Discard bind the full InterruptedTransfer row, mount and token. The existing response drain and Busy state preserve confirmed irreversible discard through rehost, shutdown and terminal response. Unstarted queries settle as Unavailable on shutdown, and the actual terminal response is retained. The flow does not Start, approve or mutate files. Disposable restart, cancellation, identity, live-job, receipt-refusal and shutdown checks passed. Native and visual acceptance remains pending. [Validation receipt](../VALIDATION_LOG.md#interrupted-file-operations-and-mkmacro-clipboard-write)

Downloads handoff preserves exact selected snapshots in a checked draft review. [Verification](../VALIDATION_LOG.md#downloads-handoff-and-calculation-comparison)

The filename review recheck showed both 280 px inputs. Entering two alternatives enabled each Keep both independently. Applying the first marked its destination Ready and preserved the second draft. Start remained disabled and no transfer was queued or started. [B01 replay](../VALIDATION_LOG.md#b01-pad-controls-and-file-review)
