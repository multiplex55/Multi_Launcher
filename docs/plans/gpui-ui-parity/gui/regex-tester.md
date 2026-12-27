# Regex Tester

G14 owns `regex-tester`. The plugin accepts exact bare `regex`, emits `regex:open` and opens `DialogCommand::RegexTester`. `RegexSession` and the existing engine/policy/persistence own evaluation. The retained dialog owns draft, selection, information section and presentation. Preset removal is a scoped inline child.

| Criterion | Source-backed behavior |
| --- | --- |
| REGEX-01 | Preserve exact pattern/flags/sample, Rust regex diagnostics and debounced current evaluation. Matches and selected capture distinguish empty and unmatched values, use exact UTF-8 spans and allow navigation without editing source. Keep bounded previews and full buffer identity. |
| REGEX-02 | Explanation, syntax/constructors, reference and examples share supported engine semantics. A constructor uses the current selection and creates one undo edit. Example and history loading preserve authored cases and applicable buffers. |
| REGEX-03 | History records accepted valid evaluation. Only explicit preset Load changes source. Save/Update retain cases and supported optional fields. Preset deletion needs exact object and current confirmation generation. Preserve invalid storage bytes and report unavailable writes. |
| REGEX-04 | Substitution and Test Cases retain their own invalidation and current identities. Clipboard import/export, match/capture and selected text effects require explicit accepted actions and exact source/selection authority. Opening, rendering or inspection makes no clipboard request. |
| REGEX-05 | Preserve remembered Dock/Pop Out, retained draft on reopen, worker result fencing, hidden-root polling and exact retained owner. Reject deferred actions after close, discarded pass or host retirement. |

Select `regex_tester_open_is_exact_and_arguments_remain_metadata`, `regex_tester_panel_lifecycle_preserves_draft_and_deduplicates_stack`, `regex_tester_open_render_and_inspection_never_access_clipboard_implicitly`, `regex_tester_explicit_match_capture_copy_handles_unicode_empty_unmatched_and_failure`, `regex_tester_host_moves_retain_revision_and_copy_only_after_accepted_child_input`, `jump_mode_regex_native_viewport_edits_cases_navigates_and_cancels_preset_removal`, `regex_visualization_constructor_is_one_undoable_edit_and_respects_discarded_passes` and `substitution_replacement_edits_coalesce_without_rerunning_accepted_matching`. `G14-EGUI-STRUCTURED-TEXT` verifies Unicode evaluation, exact match navigation, persisted synthetic history and unsupported look-around feedback.

## GPUI retained matcher

The attached editor now floats independently over Search and Dashboard. A checked native replay verified both core editor selections and Undo, exact Unicode match details and byte-identical stock history with cold Load. Passive saved pin restoration and the full visible parser diagnostic remain open. [Paired evidence](../evidence/visual/regex-tester/README.md)

Stock exact `regex` Search opens the retained tester. Pattern, the five flags and multiline Test Text feed the shared `RegexSession`. One checked due-time callback runs the existing bounded evaluation and reflects pending, invalid, suspended and truncated states. Match rows are virtualized, and details show exact UTF-8 spans and distinguish empty and unmatched captures. Previous, Next and scoped F3 preserve authored input. Close retires pending view authority and retains the draft. Restart review accounts for the exact authored draft, including a closed retained workspace.

Regex defaults to the stock Pop Out and honors saved Dock and native geometry. A checked host move retains the same session, draft, pending evaluation and selected match. Window-local editor and interaction authority retires with the old mount. Dock acknowledges the exact launcher focus delivery and foreground before retiring its source. Escape and Ctrl+W close only the owned standalone workspace outside nested overlays. Grouped tests passed for typed Search, session state and host receipts. Native tests at the matched 1516 × 937 launcher baseline must still exercise actual editor remount, Windows foreground, geometry and close.

Automatic history records only the exact current accepted pattern and flags. A single owned lane uses the shared store, preserves accepted order, survives host moves and settles before Quit or restart. Its warning preserves the store diagnostic and corrupt bytes. Scoped policy, privacy, persistence and restart tests passed. Native recording and reload evidence remain pending.

## GPUI Substitution and Test Cases

Substitution evaluates edited Replacement independently of the current match selection. The UI shows distinct disabled, pending, invalid, paused and successful output states. The UTF-8 preview is bounded at 16 KiB and the session retains the complete output. Oversized Replacement remains authored and Clear remains reachable.

Test Cases edits the same retained collection through stable case IDs. Add, Duplicate, Remove, Move Up and Down, expectation, optional labels, multiline inputs and Run or Rerun use the shared case policy and separate revisions. Stable editor and action identities preserve keyboard focus through changes. Case evaluation leaves primary results and accepted history intact. Rehost rebuilds the local editors from the retained draft. The grouped launcher tests passed. Matched native replay remains pending.

## GPUI explicit clipboard actions

Use Clipboard Text reads through the shared protected backend and replaces only Test Text. The entire draft survives an oversized import. Explicit Copy uses the full selected and accepted payload. Capture choice is scoped to the exact current match, and Test Cases Copy summary includes counts only. One checked lane validates current host and action authority after Windows clipboard acquisition and before a write. It coordinates Close, rehost and restart.

The matched Windows replay still needs actual protected refusal, clipboard contents, focus and host behavior. Ordinary editor keyboard and context-menu clipboard behavior and scoped Jump remain open.

## GPUI History controls

History lists canonical saved pattern and flag pairs. Load checks the current row, assigns its pattern and flags and focuses Pattern. Reload refreshes the store, and Retry repeats the current accepted pair. Focused History tests passed. Matched Windows replay remains pending. [Checkpoint](../CHECKPOINTS.md#g14-c-live-regex-history-controls)

## GPUI Presets

Presets lists canonical saved entries and changes the draft only through explicit Load. Save and Update preserve optional empty values and authored cases. Rename and content-only Update retain the saved ID. Delete owns a scoped inline confirmation and checks that its reviewed entry still matches the current disk record. Reload keeps the last valid rows when disk data is corrupt. Matched Windows replay remains pending. [Checkpoint](../CHECKPOINTS.md#g14-c-saved-regex-presets)

## GPUI Explanation, Reference and Examples

Explanation uses accepted session results. Reference offers search, category selection, precise syntax append and protected Copy. Examples provide filtered previews and explicit Load that preserves authored cases. Focused tests passed in the Syntax Structure batch. Windows replay remains pending. [Checkpoint](../CHECKPOINTS.md#g14-c-regex-explanation-reference-and-examples)

## GPUI Syntax Structure

The expandable virtualized tree uses accepted syntax nodes and maps Pattern selection to the relevant node. Choosing a current node reveals its exact Pattern span and associated explanations. Constructors share the stock transform and apply one checked editor edit. Matched Windows replay remains pending for selection, undo and source reveal. [Checkpoint](../CHECKPOINTS.md#g14-c-regex-syntax-structure-and-constructors)

## GPUI scoped Jump

Pattern, editable Test Text, Previous and Next hints focus their controls. A visible Match hint selects and focuses the exact row from the current evaluation. Preset review suspends the parent scope. Focused tests passed. Additional action targets, the inline review hints and matched Windows replay remain pending. [Checkpoint](../CHECKPOINTS.md#g14-d-regex-workspace-jump)

## GPUI saved pin and parser diagnostic

Saved Regex pins restore in the remembered attached or native host with launcher Search focused. Title Close protects the pin. The toolbar unpins through canonical Settings, and native Dock keeps the same editor draft. Invalid patterns expose the full Rust parser message in a scrollable alert near Pattern. Windows replay covered both saved presentations, Close, docked unpin, and exact look-around diagnostics through Dock. Native clipboard and broader secondary workflows still need evidence. [Checkpoint](../CHECKPOINTS.md#g14-p112-saved-regex-pin-and-parser-diagnostic)

### GPUI retained information selector

Both placements show one of the eleven stock sections through a single selector. The editor and information content scroll independently. Paired Windows verified default and compact geometry, the selector order, Visualize, retained Selected match, and the narrow diagnostic scroll. Exact Selected match disclosures, capture controls, and protected clipboard remain open. [Evidence](../evidence/visual/regex-tester/README.md#paired-information-selector)

### GPUI Selected match details

The stock capture choices, scalar position, exact ranges, local Copy controls and disclosures now have paired default and compact Windows evidence. The retained capture choice survives navigation and rehosting. Native clipboard effects and remaining preview and Jump details are open. [Evidence](../evidence/visual/regex-tester/README.md#paired-selected-match-details)

Oversized drafts retain their content across history, presets and rehost, with bounded previews and checked clearing. [Verification](../VALIDATION_LOG.md#regex-oversized-drafts-and-workspace-bindings)

## Test Text highlights and match reveal

Paired Windows replay verified Unicode match highlighting and reveal to distant results. Corrected GPUI replay showed zero-width line markers, navigation wrap, Dock and Pop Out retention, invalid-pattern clearing and Undo. Revealing another match left Test Text typing at the prior caret. UI Automation reported Pattern focus. Full Jump and visual acceptance remain open. [Evidence](../VALIDATION_LOG.md#g14-p112-regex-tester-highlights-and-match-reveal)

## Selectable match previews

Paired Ctrl+A reached EOF independently in the read-only previews. Typing and Backspace left source and preview unchanged. GPUI retained the highlight where stock cleared it. Selected-substring Copy has mock clipboard coverage, including a stale selection refusal. Real clipboard delivery remains open. [Evidence](../VALIDATION_LOG.md#g14-p112-regex-selectable-previews)

## Capture group Jump

Corrected Windows replay verified popup-only hints, fresh Return selecting the checked capture, Escape keeping the previous capture, and Dock and Pop Out retention. Stock keeps the popup after Return. GPUI dismisses it. Root hint assignments differ and UI Automation reports Pattern focus. Remaining Jump controls and full acceptance stay open. [Evidence](../VALIDATION_LOG.md#g14-p112-regex-capture-group-jump)

## Parent and Information Jump

Paired Windows replay verified parent flags, section navigation and match disclosures, and popup-only Information Jump. GPUI scrolling retires clipped hints before a fresh Jump. Escape preserves the section and Return applies it on the checked host. Final Windows replay verified readable labels with badges and retained Information and Capture Jump through Dock and Pop Out. Syntax structure Jump is recorded below. Formal acceptance remains open. [Evidence](../VALIDATION_LOG.md#g14-p112-regex-parent-and-information-jump)

## Syntax structure Jump

Paired Windows replay verified focus-only constructor hints, explicit activation, fold and reopen, literal selection and Undo. GPUI Explanation opened for the exact byte range. Corrected GPUI replay kept focus in Information and allowed immediate Jump back to Syntax, retaining selection through Dock and Pop Out. Fast Jump immediately after typing can still miss. [Evidence](../VALIDATION_LOG.md#g14-p112-regex-syntax-structure-jump)

## Reference and Examples Jump

Paired Windows replay verified filter and category targeting. Hints focused Append and Load, and a fresh Return committed them. Filtering out all matching examples removed Load. GPUI Copy was focused without writing to the clipboard. Corrected popup height matched the six visible stock hints and excluded clipped rows after scrolling. Dock and Pop Out retained the category. Full acceptance remains open. [Evidence](../VALIDATION_LOG.md#g14-p112-regex-reference-and-examples-jump)

## History Jump

Stock Windows replay verified focus-only Load hints, fresh Return loading the exact history item, and Retry appearing once the pattern matched. GPUI History entry exposed a duplicate accessibility node crash through both Jump and pointer. The corrected candidate opened History through both routes, matched stock History bytes after Load, Retry and Reload, and retained Test Text across rehosting. A clipped duplicate-looking row gained a hint only when scrolled into view, and the exact full pattern loaded. Inactive refresh remains unverified. [Evidence](../VALIDATION_LOG.md#g14-p112-regex-history-jump)

## Presets Jump

Paired Windows replay verified selection independent of Load, and confirmation-only Delete with cancellation preserving the original preset file. Stock Confirm migrated the disposable v1 file to v2. Corrected GPUI replay verified Include toggles and selected context. Confirm produced the exact stock v2 file. Loading Accent retained Test Text because its sample was omitted. [Evidence](../VALIDATION_LOG.md#g14-p112-regex-presets-jump)

## Substitution and Clipboard Jump

Paired Windows replay verified exact preview text, unchanged input and focus-only Copy Replacement Result. GPUI removed the hint when Preview was off and retained that state through Dock and Pop Out. Clipboard writes have mock evidence only. A later replay verified restored GPUI Clipboard guidance. [Evidence](../VALIDATION_LOG.md#g14-p112-regex-substitution-and-clipboard-jump)

## Test Cases Jump and oversized editor recovery

Paired Windows replay verified Add, named inputs, Match and No match, duplication, removal and fold retention. Corrected GPUI kept the footer visible and retained both test inputs and outcomes through Dock and Pop Out. Oversized Pattern and Test Text Clear guards have automated and static evidence only. Native held-key and full visual acceptance remain open. [Evidence](../VALIDATION_LOG.md#g14-p112-regex-test-cases-jump)
