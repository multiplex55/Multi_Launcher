# Duplicate Finder

G10 owns `duplicate-finder`. The built-in `duplicate_finder` plugin matches `dff` and emits the payload-free `dff:open` action. Egui owns its draft and retained host in `src/gui/duplicate_finder_dialog.rs`. The GPUI docked view owns its draft in `src/gpui_frontend/duplicate_finder.rs`. Both use the stock session and bounded shared projection. The content comparison engine keeps exact root, alias and native file proofs.

| Criterion | Source-backed behavior |
| --- | --- |
| DUPLICATE-01 | Open with no implicit scan. Add or remove explicit draft roots through the inline path or owned native folder picker. Verify both picker admission and the accepted current host before applying its result. Removing a root edits the draft. Source files remain read-only. |
| DUPLICATE-02 | Explicit Start Scan uses the current roots. Show traversal, hashing, comparison, bounded diagnostics and Complete/Partial/Cancelled/Failed state. An accepted Cancel withdraws result authority and Start remains unavailable until the worker drains. A true close retires scan and cached rows. Reopen preserves the root draft. |
| DUPLICATE-03 | Render bounded groups and exact member paths, per-size and status data. Keep verified and unverified identity distinctions and report distinct files and logical duplicate bytes. Results expose member Open and Reveal and group Copy Paths under current action proof. |
| DUPLICATE-04 | Revalidate the exact selected alias, owner and current metadata before member actions. Copy Paths revalidates each verified member and preserves size bounds. Unknown identity rows can be displayed. Action availability follows current proof. |
| DUPLICATE-05 | Preserve one session through Dock/Pop Out, saved presentation and geometry, hidden-root work and pinned close ownership. Retained passes, current epoch, host and target generation gate interactions. Close or discarded rendering cannot replay an action. |

`G10-EGUI-DUPLICATE-VERIFIED-GROUP` records the stock launcher and the three-file read-only fixture. It exposed one verified group, two four-byte identical files and four logical duplicate bytes. A native popout opened. Retained result content still needs a native check. The GPUI docked draft, worker status and exact virtualized report have focused evidence. Pair both frontends at 1516 × 937 with two identical four-byte files and the same-size different file, then confirm the files remain byte-exact. Remembered presentation, result actions and live GUI lifecycle checks remain open. [Focused Duplicate Finder evidence](../CHECKPOINTS.md#g10-docked-read-only-duplicate-finder)

## Matched Windows capture

Both frontends reached one verified group (two identical 4-byte files, four logical duplicate bytes) from an explicit scan of the same three-file fixture. Both left fixture contents unchanged. Stock maintained the completed report through Pop Out and Dock. GPUI currently has an inline report with no native presentation or result actions. Build the floating and retained native host first, then wire the stock checked member and group actions. [Visual evidence](../evidence/visual/duplicate-finder/README.md)

The shared floating and native hosts now keep the completed verified report and unsubmitted folder draft through Pop Out/Dock. True close/reopen retains roots and the remembered presentation and returns the report to idle. Checked result actions remain open. [Validation](../VALIDATION_LOG.md#g10-p203-duplicate-finder-retained-windowing)

Member Open and Reveal and group Copy Paths now use the exact verified alias proof shared with stock. Windows verified attached Open/Reveal, stale-file rejection and native Reveal followed by Dock. Active scans retained work and cancelled in both destination hosts. At narrower attached geometry, the root draft list can collapse from view while the completed result and footer remain visible. Native Copy Paths remains pending an isolated clipboard. [Validation](../VALIDATION_LOG.md#g10-p203-duplicate-finder-checked-report-actions)

The compact layout now keeps the selected roots and Remove visible beside completed results. Removing a draft root disables Start Scan and leaves the previous verified report available. [Validation](../VALIDATION_LOG.md#g10-p203-duplicate-finder-compact-roots)
